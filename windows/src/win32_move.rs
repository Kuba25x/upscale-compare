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

/// Win32 `WM_SIZE` `wParam` type constants mirrored here for platform-independent testing.
pub const SIZE_RESTORED_TYPE: usize = 0;
pub const SIZE_MINIMIZED_TYPE: usize = 1;
pub const SIZE_MAXIMIZED_TYPE: usize = 2;

/// Root background color (`BG_ROOT = #101114`) encoded as a Win32 `COLORREF` (`0x00BBGGRR`).
pub const BG_ROOT_RGB: (u8, u8, u8) = (0x10, 0x11, 0x14);
pub const BG_ROOT_COLORREF: u32 = rgb_to_colorref(BG_ROOT_RGB.0, BG_ROOT_RGB.1, BG_ROOT_RGB.2);

pub const fn rgb_to_colorref(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitSizeMoveFlush {
    pub sync_final_position: bool,
    pub request_repaint: bool,
}

/// Tracks whether the window is inside a pure move drag (`WM_ENTERSIZEMOVE` without any
/// resize or DPI change) or minimized (`WM_SIZE(SIZE_MINIMIZED)`) so redundant or stale
/// repaints can be suppressed cleanly.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MoveDragFilter {
    in_size_move: bool,
    resized_during_size_move: bool,
    deferred_move: bool,
    deferred_paint: bool,
    minimized: bool,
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

    /// Called on `WM_SIZE` with the Win32 `wParam` size type (`SIZE_MINIMIZED`, `SIZE_RESTORED`,
    /// `SIZE_MAXIMIZED`, etc.). Tracks minimized state so `WM_PAINT` during minimize does not
    /// trigger stale swapchain presents while the window has a `0x0` client rect.
    pub fn on_size(&mut self, size_type: usize) {
        self.on_size_or_dpi_change();
        self.minimized = size_type == SIZE_MINIMIZED_TYPE;
    }

    pub fn is_minimized(&self) -> bool {
        self.minimized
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

    /// Returns `true` if `WM_PAINT` should be validated immediately without invoking
    /// `winit`/`eframe` rendering (either because the window is minimized or because a
    /// pure move drag is active).
    pub fn should_skip_paint(&mut self) -> bool {
        if self.minimized {
            true
        } else {
            self.should_defer_paint()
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
    use super::{MoveDragFilter, PanCursor, BG_ROOT_COLORREF};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicPtr, AtomicU8, Ordering};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Dwm::{
        DwmEnableBlurBehindWindow, DWM_BB_ENABLE, DWM_BLURBEHIND,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        CreateSolidBrush, DeleteObject, FillRect, InvalidateRect, ValidateRect, HBRUSH, HDC,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GetClientRect, GetWindowRect, LoadImageW, PostMessageW, SetCursor,
        ShowWindow, HCURSOR, HTCLIENT, IMAGE_CURSOR, LR_DEFAULTSIZE, LR_SHARED, SM_CXCURSOR,
        SM_CYCURSOR, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, WINDOWPOS, WM_DPICHANGED,
        WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT,
        WM_SETCURSOR, WM_SIZE, WM_SIZING, WM_WINDOWPOSCHANGED,
    };

    const SUBCLASS_ID: usize = 0x5553_434D; // "USCM"
    const GRAB_CURSOR_RES_ID: usize = 101;
    const GRABBING_CURSOR_RES_ID: usize = 102;

    static PAN_CURSOR: AtomicU8 = AtomicU8::new(PanCursor::Default as u8);
    static ROOT_HWND: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
    static GRAB_CURSOR: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
    static GRABBING_CURSOR: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

    struct SubclassState {
        filter: MoveDragFilter,
        bg_brush: HBRUSH,
    }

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
        let state_ptr = dw_ref_data as *mut SubclassState;
        if state_ptr.is_null() {
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }

        if msg == WM_NCDESTROY {
            ROOT_HWND.store(std::ptr::null_mut(), Ordering::Release);
            PAN_CURSOR.store(PanCursor::Default as u8, Ordering::Release);
            GRAB_CURSOR.store(std::ptr::null_mut(), Ordering::Release);
            GRABBING_CURSOR.store(std::ptr::null_mut(), Ordering::Release);
            let _ = RemoveWindowSubclass(hwnd, Some(move_drag_subclass_proc), uid_subclass);
            let boxed = Box::from_raw(state_ptr);
            if !boxed.bg_brush.is_null() {
                DeleteObject(boxed.bg_brush as _);
            }
            drop(boxed);
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }

        let state = &mut *state_ptr;
        match msg {
            WM_ERASEBKGND => {
                // Keep the Win32 GDI redirection surface painted with BG_ROOT (#101114) so
                // maximize/resize/close transitions never expose an unpainted white/stale GDI
                // bitmap behind the DX12 DirectComposition swapchain.
                if !state.bg_brush.is_null() && wparam != 0 {
                    let mut rect = RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    if GetClientRect(hwnd, &mut rect) != 0 {
                        FillRect(wparam as HDC, &rect, state.bg_brush);
                        return 1;
                    }
                }
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            WM_ENTERSIZEMOVE => {
                state.filter.on_enter_size_move();
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            WM_DPICHANGED => {
                state.filter.on_size_or_dpi_change();
                let res = DefSubclassProc(hwnd, msg, wparam, lparam);
                refresh_cursor_resources(hwnd);
                res
            }
            WM_SIZING => {
                state.filter.on_size_or_dpi_change();
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            WM_SIZE => {
                state.filter.on_size(wparam);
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
                if !wp.is_null() && state.filter.should_defer_window_pos_changed((*wp).flags) {
                    // Forward to DefWindowProcW directly so Windows completes its default
                    // move bookkeeping without triggering winit's WindowEvent::Moved repaint.
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                } else {
                    DefSubclassProc(hwnd, msg, wparam, lparam)
                }
            }
            WM_PAINT => {
                if state.filter.should_skip_paint() {
                    // Clear pending RDW_INTERNALPAINT / update rect so Windows does not
                    // re-emit WM_PAINT in a loop while DWM moves the retained surface or
                    // while the window is minimized.
                    ValidateRect(hwnd, std::ptr::null());
                    0
                } else {
                    DefSubclassProc(hwnd, msg, wparam, lparam)
                }
            }
            WM_EXITSIZEMOVE => {
                let flush = state.filter.on_exit_size_move();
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

        // Disable winit's legacy DwmEnableBlurBehindWindow (enabled automatically when
        // ViewportBuilder::with_transparent(true) is set to request DXGI_ALPHA_MODE_PREMULTIPLIED
        // on our DirectComposition swapchain). Keeping the HWND's GDI redirection bitmap opaque
        // prevents see-through/additive GDI artifacts during fast resize while the DirectComposition
        // swapchain remains DXGI_ALPHA_MODE_PREMULTIPLIED (DWM Composed: Flip, no MPO promotion).
        let disable_blur = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE,
            fEnable: 0,
            hRgnBlur: std::ptr::null_mut(),
            fTransitionOnMaximized: 0,
        };
        unsafe {
            let _ = DwmEnableBlurBehindWindow(hwnd, &disable_blur);
        }

        let bg_brush = unsafe { CreateSolidBrush(BG_ROOT_COLORREF) };
        let state_ptr = Box::into_raw(Box::new(SubclassState {
            filter: MoveDragFilter::default(),
            bg_brush,
        }));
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
                let boxed = Box::from_raw(state_ptr);
                if !boxed.bg_brush.is_null() {
                    DeleteObject(boxed.bg_brush as _);
                }
            }
        } else {
            ROOT_HWND.store(hwnd, Ordering::Release);
            unsafe {
                refresh_cursor_resources(hwnd);
            }
        }
    }

    /// Hides the root Win32 window before synchronous exit cleanup and swapchain teardown so
    /// DWM stops compositing/animating the window before `DestroyWindow` detaches the swapchain.
    pub fn hide_window_for_exit() {
        let hwnd = ROOT_HWND.load(Ordering::Acquire);
        if !hwnd.is_null() {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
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
pub use imp::{hide_window_for_exit, install_smooth_move_subclass, set_pan_cursor};

#[cfg(not(target_os = "windows"))]
pub fn install_smooth_move_subclass(_cc: &eframe::CreationContext<'_>) {}

#[cfg(not(target_os = "windows"))]
pub fn hide_window_for_exit() {}

#[cfg(not(target_os = "windows"))]
pub fn set_pan_cursor(_cursor: PanCursor, _pointer_in_window: bool) {}
