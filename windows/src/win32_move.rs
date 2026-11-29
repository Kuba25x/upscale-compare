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

#[cfg(target_os = "windows")]
mod imp {
    use super::MoveDragFilter;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GetWindowRect, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, WINDOWPOS,
        WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE, WM_NCDESTROY, WM_PAINT, WM_SIZE,
        WM_SIZING, WM_WINDOWPOSCHANGED,
    };

    const SUBCLASS_ID: usize = 0x5553_434D; // "USCM"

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
            WM_SIZING | WM_SIZE | WM_DPICHANGED => {
                state.on_size_or_dpi_change();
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
        }
    }
}

#[cfg(target_os = "windows")]
pub use imp::install_smooth_move_subclass;

#[cfg(not(target_os = "windows"))]
pub fn install_smooth_move_subclass(_cc: &eframe::CreationContext<'_>) {}
