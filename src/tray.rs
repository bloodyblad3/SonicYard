use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
                DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, LoadCursorW,
                LoadIconW, MF_STRING, MSG, PostQuitMessage, RegisterClassW, SetForegroundWindow,
                TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WNDCLASSW, WM_APP, WM_COMMAND,
                WM_DESTROY, WM_RBUTTONUP, WINDOW_EX_STYLE, WINDOW_STYLE,
            },
        },
    },
    core::{Error, PCWSTR, Result, w},
};

const TRAY_MESSAGE: u32 = WM_APP + 1;
const EXIT_COMMAND: usize = 1;

pub fn run(stopping: Arc<AtomicBool>) -> Result<()> {
    let instance = unsafe { GetModuleHandleW(None)? };
    let class_name = w!("SonicYardHiddenWindow");
    let cursor = unsafe { LoadCursorW(None, windows::Win32::UI::WindowsAndMessaging::IDC_ARROW)? };
    let window_class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        hCursor: cursor,
        lpszClassName: class_name,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(Error::from_win32());
    }

    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            class_name,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            instance,
            None,
        )?
    };
    let icon = unsafe {
        LoadIconW(
            None,
            windows::Win32::UI::WindowsAndMessaging::IDI_APPLICATION,
        )?
    };
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: TRAY_MESSAGE,
        hIcon: icon,
        ..Default::default()
    };
    let tooltip = "SonicYard".encode_utf16().collect::<Vec<_>>();
    data.szTip[..tooltip.len()].copy_from_slice(&tooltip);
    if !unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
        unsafe {
            DestroyWindow(hwnd);
        }
        return Err(Error::from_win32());
    }

    let mut message = MSG::default();
    loop {
        let received = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if received.0 == -1 {
            stopping.store(true, Ordering::Release);
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &data);
                DestroyWindow(hwnd);
            }
            return Err(Error::from_win32());
        }
        if received.0 == 0 {
            break;
        }
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    stopping.store(true, Ordering::Release);
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &data);
        DestroyWindow(hwnd);
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        TRAY_MESSAGE if lparam.0 as u32 == WM_RBUTTONUP => {
            if let Err(error) = unsafe { show_menu(hwnd) } {
                tracing::error!(%error, "could not open tray menu");
            }
            LRESULT(0)
        }
        WM_COMMAND if wparam.0 & 0xffff == EXIT_COMMAND => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

unsafe fn show_menu(hwnd: HWND) -> Result<()> {
    let menu = unsafe { CreatePopupMenu()? };
    let label: PCWSTR = w!("Exit");
    if !unsafe { AppendMenuW(menu, MF_STRING, EXIT_COMMAND, label) }.as_bool() {
        unsafe {
            DestroyMenu(menu);
        }
        return Err(Error::from_win32());
    }

    let mut point = POINT::default();
    if !unsafe { GetCursorPos(&mut point) }.as_bool() {
        unsafe {
            DestroyMenu(menu);
        }
        return Err(Error::from_win32());
    }
    unsafe {
        SetForegroundWindow(hwnd);
        TrackPopupMenu(menu, TPM_RIGHTBUTTON, point.x, point.y, 0, hwnd, None);
        DestroyMenu(menu);
    }
    Ok(())
}
