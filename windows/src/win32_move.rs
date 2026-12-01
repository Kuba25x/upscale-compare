//! Smooth native Windows window-drag optimization.
//!
//! When dragging a non-maximized Win32 window across the desktop, Windows enters a modal
//! move loop (`WM_ENTERSIZEMOVE` .. `WM_EXITSIZEMOVE`) and DWM glides the already-presented
//! DX12 flip-model swapchain surface at the monitor's native refresh rate (e.g. 180 Hz)
//! without requiring the application to repaint its client area.
//!
//! By default, `winit` + `egui-winit` + `eframe` wake up on every mouse poll during a drag:
//! - `winit` emits `WindowEvent::Moved` on every `WM_WINDOWPOSCHANGED`, and `egui-winit`
//!   marks `Moved` as `repaint: true`.
//! - `winit` emits `DeviceEvent::MouseMotion` from `WM_INPUT`, and `eframe` requests a
//!   repaint whenever the root viewport is focused.
//!
//! Both trigger `RedrawWindow(..., RDW_INTERNALPAINT)` → synchronous `WM_PAINT` → full
//! `egui` layout/tessellation + DX12 `acquire_texture`/`Present` inside Windows' modal move
//! loop, contending with DWM's move composition and stalling `SetWindowPos` updates.
//!
//! This module installs a lightweight Win32 window subclass (`SetWindowSubclass`) on the
//! root `HWND` that defers pure-move `WM_WINDOWPOSCHANGED` notifications and `WM_PAINT`
//! requests while a pure move drag is in progress, then flushes the final window position
//! and a single repaint on `WM_EXITSIZEMOVE`. Resizes (`WM_SIZING` / `WM_SIZE` / missing
//! `SWP_NOSIZE`) and DPI changes (`WM_DPICHANGED`) immediately bypass deferral so live
//! resizing and multi-monitor DPI transitions remain fully responsive.

/// Win32 `SWP_*` flag constants mirrored here so [`MoveDragFilter`] stays platform-independent
/// and directly unit-testable on non-Windows hosts as well.
pub const SWP_NOSIZE_FLAG: u32 = 0x0001;
pub const SWP_NOMOVE_FLAG: u32 = 0x0002;
pub const SWP_FRAMECHANGED_FLAG: u32 = 0x0020;
pub const SWP_SHOWWINDOW_FLAG: u32 = 0x0040;
pub const SWP_HIDEWINDOW_FLAG: u32 = 0x0080;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitSizeMoveFlush {
    pub sync_final_position: bool,
    pub request_repaint: bool,
}

/// Tracks whether the window is inside a pure move drag (`WM_ENTERSIZEMOVE` without any
/// resize or DPI change) so redundant repaints can be deferred until `WM_EXITSIZEMOVE`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MoveDragFilter {
    in_size_move: bool,
    resized_during_size_move: bool,
    deferred_move: bool,
    deferred_paint: bool,
}

impl MoveDragFilter {
    pub fn on_enter_size_move(&mut self) {
        self.in_size_move = true;
        self.resized_during_size_move = false;
        self.deferred_move = false;
        self.deferred_paint = false;
    }

    /// Called on `WM_SIZING`, `WM_SIZE`, or `WM_DPICHANGED`. Immediately disables move-only
    /// deferral so live window resizing and cross-DPI monitor transitions paint normally.
    pub fn on_size_or_dpi_change(&mut self) {
        if self.in_size_move {
            self.resized_during_size_move = true;
        }
    }

    /// Returns `true` if a `WM_WINDOWPOSCHANGED` message represents a pure position change
    /// during an active move drag and should bypass `winit`'s `WindowEvent::Moved` dispatch.
    pub fn should_defer_window_pos_changed(&mut self, flags: u32) -> bool {
        if !self.in_size_move || self.resized_during_size_move {
            return false;
        }

        let has_move = (flags & SWP_NOMOVE_FLAG) == 0;
        let no_size = (flags & SWP_NOSIZE_FLAG) != 0;
        let state_changed =
            (flags & (SWP_FRAMECHANGED_FLAG | SWP_SHOWWINDOW_FLAG | SWP_HIDEWINDOW_FLAG)) != 0;

        if !no_size || state_changed {
            self.resized_during_size_move = true;
            return false;
        }

        if has_move {
            self.deferred_move = true;
            return true;
        }

        false
    }

    /// Returns `true` if a `WM_PAINT` message arrived during a pure move drag and can be
    /// validated immediately (letting DWM glide the retained DX12 flip-model swapchain)
    /// and replayed once the drag finishes.
    pub fn should_defer_paint(&mut self) -> bool {
        if self.in_size_move && !self.resized_during_size_move {
            self.deferred_paint = true;
            true
        } else {
            false
        }
    }

    /// Ends the modal size/move session and returns which deferred notifications should be
    /// flushed back to `winit`/`eframe`.
    pub fn on_exit_size_move(&mut self) -> ExitSizeMoveFlush {
        self.in_size_move = false;
        self.resized_during_size_move = false;
        let sync_final_position = std::mem::take(&mut self.deferred_move);
        let request_repaint = std::mem::take(&mut self.deferred_paint);
        ExitSizeMoveFlush {
            sync_final_position,
            request_repaint,
        }
    }
}

/// Stage pan cursor override used on Windows where `winit` maps `CursorIcon::Grab` and
/// `CursorIcon::Grabbing` to `IDC_SIZEALL` (4-way arrows) instead of open/closed hands.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PanCursor {
    #[default]
    Default = 0,
    Grab = 1,
    Grabbing = 2,
}

impl PanCursor {
    pub fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::Grab,
            2 => Self::Grabbing,
            _ => Self::Default,
        }
    }

    /// Returns whether a transition between `prev` and `next` crosses the boundary between
    /// our custom hand cursor and `winit`'s standard cursor set (requiring a `WM_SETCURSOR`
    /// resync after `egui-winit` finishes updating its cursor).
    pub fn needs_setcursor_resync(prev: Self, next: Self) -> bool {
        prev != next && (prev == Self::Default || next == Self::Default)
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::{MoveDragFilter, PanCursor};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicPtr, AtomicU8, Ordering};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GetWindowRect, LoadImageW, PostMessageW, SetCursor, HCURSOR, HTCLIENT,
        IMAGE_CURSOR, LR_DEFAULTSIZE, LR_SHARED, SM_CXCURSOR, SM_CYCURSOR, SWP_NOACTIVATE,
        SWP_NOSIZE, SWP_NOZORDER, WINDOWPOS, WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE,
        WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT, WM_SETCURSOR, WM_SIZE, WM_SIZING,
        WM_WINDOWPOSCHANGED,
    };

    const SUBCLASS_ID: usize = 0x5553_434D; // "USCM"
    const GRAB_CURSOR_RES_ID: usize = 101;
    const GRABBING_CURSOR_RES_ID: usize = 102;

    static PAN_CURSOR: AtomicU8 = AtomicU8::new(PanCursor::Default as u8);
    static ROOT_HWND: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
    static GRAB_CURSOR: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
    static GRABBING_CURSOR: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

    unsafe fn load_cursor_resource(hwnd: HWND, res_id: usize) -> HCURSOR {
        let hinst = GetModuleHandleW(std::ptr::null());
        if hinst.is_null() {
            return std::ptr::null_mut();
        }
        let dpi = GetDpiForWindow(hwnd);
        let (cx, cy, flags) = if dpi > 0 {
            let cx = GetSystemMetricsForDpi(SM_CXCURSOR, dpi);
            let cy = GetSystemMetricsForDpi(SM_CYCURSOR, dpi);
            if cx > 0 && cy > 0 {
                (cx, cy, LR_SHARED)
            } else {
                (0, 0, LR_DEFAULTSIZE | LR_SHARED)
            }
        } else {
            (0, 0, LR_DEFAULTSIZE | LR_SHARED)
        };
        let cursor = LoadImageW(hinst, res_id as *const u16, IMAGE_CURSOR, cx, cy, flags);
        if !cursor.is_null() || (cx == 0 && cy == 0) {
            cursor
        } else {
            LoadImageW(
                hinst,
                res_id as *const u16,
                IMAGE_CURSOR,
                0,
                0,
                LR_DEFAULTSIZE | LR_SHARED,
            )
        }
    }

    unsafe fn refresh_cursor_resources(hwnd: HWND) {
        let grab = load_cursor_resource(hwnd, GRAB_CURSOR_RES_ID);
        let grabbing = load_cursor_resource(hwnd, GRABBING_CURSOR_RES_ID);
        GRAB_CURSOR.store(grab, Ordering::Release);
        GRABBING_CURSOR.store(grabbing, Ordering::Release);
    }

    fn cursor_handle_for(mode: PanCursor) -> HCURSOR {
        match mode {
            PanCursor::Default => std::ptr::null_mut(),
            PanCursor::Grab => GRAB_CURSOR.load(Ordering::Acquire),
            PanCursor::Grabbing => GRABBING_CURSOR.load(Ordering::Acquire),
        }
    }

    unsafe extern "system" fn move_drag_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        uid_subclass: usize,
        dw_ref_data: usize,
    ) -> LRESULT {
        let state_ptr = dw_ref_data as *mut MoveDragFilter;
        if state_ptr.is_null() {
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }

        if msg == WM_NCDESTROY {
            ROOT_HWND.store(std::ptr::null_mut(), Ordering::Release);
            PAN_CURSOR.store(PanCursor::Default as u8, Ordering::Release);
            GRAB_CURSOR.store(std::ptr::null_mut(), Ordering::Release);
            GRABBING_CURSOR.store(std::ptr::null_mut(), Ordering::Release);
            let _ = RemoveWindowSubclass(hwnd, Some(move_drag_subclass_proc), uid_subclass);
            drop(Box::from_raw(state_ptr));
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }

        let state = &mut *state_ptr;
        match msg {
            WM_ENTERSIZEMOVE => {
                state.on_enter_size_move();
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            WM_DPICHANGED => {
                state.on_size_or_dpi_change();
                let res = DefSubclassProc(hwnd, msg, wparam, lparam);
                refresh_cursor_resources(hwnd);
                res
            }
            WM_SIZING | WM_SIZE => {
                state.on_size_or_dpi_change();
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            WM_SETCURSOR => {
                let hit_test = (lparam as u32) & 0xFFFF;
                if hit_test == HTCLIENT {
                    let mode = PanCursor::from_u8(PAN_CURSOR.load(Ordering::Acquire));
                    let hcursor = cursor_handle_for(mode);
                    if !hcursor.is_null() {
                        SetCursor(hcursor);
                        return 1;
                    }
                }
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            WM_WINDOWPOSCHANGED => {
                let wp = lparam as *const WINDOWPOS;
                if !wp.is_null() && state.should_defer_window_pos_changed((*wp).flags) {
                    // Forward to DefWindowProcW directly so Windows completes its default
                    // move bookkeeping without triggering winit's WindowEvent::Moved repaint.
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                } else {
                    DefSubclassProc(hwnd, msg, wparam, lparam)
                }
            }
            WM_PAINT => {
                if state.should_defer_paint() {
                    // Clear pending RDW_INTERNALPAINT / update rect so Windows does not
                    // re-emit WM_PAINT in a loop while DWM moves the retained DX12 surface.
                    ValidateRect(hwnd, std::ptr::null());
                    0
                } else {
                    DefSubclassProc(hwnd, msg, wparam, lparam)
                }
            }
            WM_EXITSIZEMOVE => {
                let flush = state.on_exit_size_move();
                let res = DefSubclassProc(hwnd, msg, wparam, lparam);

                if flush.sync_final_position {
                    let mut rect = RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    if GetWindowRect(hwnd, &mut rect) != 0 {
                        let wp = WINDOWPOS {
                            hwnd,
                            hwndInsertAfter: std::ptr::null_mut(),
                            x: rect.left,
                            y: rect.top,
                            cx: rect.right - rect.left,
                            cy: rect.bottom - rect.top,
                            flags: SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        };
                        DefSubclassProc(
                            hwnd,
                            WM_WINDOWPOSCHANGED,
                            0,
                            (&wp as *const WINDOWPOS) as LPARAM,
                        );
                    }
                }

                if flush.request_repaint {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }

                res
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }

    pub fn install_smooth_move_subclass(cc: &eframe::CreationContext<'_>) {
        let Ok(handle) = cc.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return;
        };
        let hwnd = win32.hwnd.get() as HWND;
        if hwnd.is_null() {
            return;
        }

        let state_ptr = Box::into_raw(Box::new(MoveDragFilter::default()));
        let installed = unsafe {
            SetWindowSubclass(
                hwnd,
                Some(move_drag_subclass_proc),
                SUBCLASS_ID,
                state_ptr as usize,
            )
        };
        if installed == 0 {
            unsafe {
                drop(Box::from_raw(state_ptr));
            }
        } else {
            ROOT_HWND.store(hwnd, Ordering::Release);
            unsafe {
                refresh_cursor_resources(hwnd);
            }
        }
    }

    pub fn set_pan_cursor(cursor: PanCursor, pointer_in_window: bool) {
        let prev = PanCursor::from_u8(PAN_CURSOR.swap(cursor as u8, Ordering::AcqRel));
        if prev == cursor || !pointer_in_window {
            return;
        }

        let hcursor = cursor_handle_for(cursor);
        if !hcursor.is_null() {
            unsafe {
                SetCursor(hcursor);
            }
        }

        if PanCursor::needs_setcursor_resync(prev, cursor) {
            let hwnd = ROOT_HWND.load(Ordering::Acquire);
            if !hwnd.is_null() {
                let lparam = (((WM_MOUSEMOVE & 0xFFFF) << 16) | (HTCLIENT & 0xFFFF)) as LPARAM;
                unsafe {
                    let _ = PostMessageW(hwnd, WM_SETCURSOR, hwnd as WPARAM, lparam);
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
pub use imp::{install_smooth_move_subclass, set_pan_cursor};

#[cfg(not(target_os = "windows"))]
pub fn install_smooth_move_subclass(_cc: &eframe::CreationContext<'_>) {}

#[cfg(not(target_os = "windows"))]
pub fn set_pan_cursor(_cursor: PanCursor, _pointer_in_window: bool) {}
