#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ble;
mod ble_assembler;
mod config;
mod crypto;
mod relay;
mod ui;

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    ui::run_tray_app();

    unsafe {
        CoUninitialize();
    }
}
