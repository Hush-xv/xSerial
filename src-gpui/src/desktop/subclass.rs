//! Reasonix-Desktop `subclass.rs` adapted for xSerial.
//!
//! Imports `GetWindowSubclass` from `comctl32.dll` by ordinal 411 so processes
//! without a ComCtl32 v6 activation context still bind safely against 5.82.
#[cfg(windows)]
mod native {
    use windows::{
        Win32::{Foundation::HWND, UI::Shell::SUBCLASSPROC},
        core::BOOL,
    };

    #[link(name = "comctl32.dll", kind = "raw-dylib", modifiers = "+verbatim")]
    unsafe extern "system" {
        #[link_ordinal(411)]
        fn xserial_get_window_subclass_ordinal(
            hwnd: HWND,
            procedure: SUBCLASSPROC,
            id: usize,
            data: *mut usize,
        ) -> BOOL;
    }

    /// Reference data of the subclass `(procedure, id)` on `hwnd`, if installed.
    pub fn data(hwnd: HWND, procedure: SUBCLASSPROC, id: usize) -> Option<usize> {
        let mut data = 0;
        // SAFETY: only reads the window's subclass list; `data` outlives the call.
        unsafe { xserial_get_window_subclass_ordinal(hwnd, procedure, id, &mut data) }
            .as_bool()
            .then_some(data)
    }
}

#[cfg(windows)]
pub(super) use native::data;
