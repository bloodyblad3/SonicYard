use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use windows::{
    core::{w, Error, Result, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD,
                NIM_DELETE, NOTIFYICONDATAW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
                DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, LoadCursorW, LoadIconW,
                PostQuitMessage, RegisterClassW, SetForegroundWindow, TrackPopupMenu,
                TranslateMessage, MF_STRING, MSG, SW_SHOWNORMAL, TPM_RIGHTBUTTON, WINDOW_EX_STYLE,
                WINDOW_STYLE, WM_APP, WM_COMMAND, WM_DESTROY, WM_RBUTTONUP, WNDCLASSW,
            },
        },
    },
};

const TRAY_MESSAGE: u32 = WM_APP + 1;
const EXIT_COMMAND: usize = 1;
const GITHUB_COMMAND: usize = 2;
const TRAY_ICON_RESOURCE: usize = 2;

pub fn run(stopping: Arc<AtomicBool>) -> Result<()> {
    let instance = unsafe { GetModuleHandleW(None)? };
    let class_name = w!("SonicYardHiddenWindow");
    let cursor = unsafe { LoadCursorW(None, windows::Win32::UI::WindowsAndMessaging::IDC_ARROW)? };
    let icon = unsafe {
        LoadIconW(
            Some(instance.into()),
            PCWSTR(TRAY_ICON_RESOURCE as *const u16),
        )?
    };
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
            Some(instance.into()),
            None,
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
        let error = Error::from_win32();
        if let Err(error) = unsafe { DestroyWindow(hwnd) } {
            tracing::warn!(%error, "could not destroy tray window after icon registration failed");
        }
        return Err(error);
    }

    let mut message = MSG::default();
    loop {
        let received = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if received.0 == -1 {
            let error = Error::from_win32();
            stopping.store(true, Ordering::Release);
            unsafe {
                if !Shell_NotifyIconW(NIM_DELETE, &data).as_bool() {
                    tracing::warn!("could not remove tray icon");
                }
                if let Err(error) = DestroyWindow(hwnd) {
                    tracing::warn!(%error, "could not destroy tray window");
                }
            }
            return Err(error);
        }
        if received.0 == 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    stopping.store(true, Ordering::Release);
    unsafe {
        if !Shell_NotifyIconW(NIM_DELETE, &data).as_bool() {
            tracing::warn!("could not remove tray icon");
        }
        if let Err(error) = DestroyWindow(hwnd) {
            tracing::warn!(%error, "could not destroy tray window");
        }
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
        WM_COMMAND if wparam.0 & 0xffff == GITHUB_COMMAND => {
            let result = unsafe {
                ShellExecuteW(
                    None,
                    w!("open"),
                    w!("https://github.com/bloodyblad3/SonicYard"),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                )
            };
            if result.0 as usize <= 32 {
                tracing::error!(
                    code = result.0 as usize,
                    "could not open the SonicYard repository"
                );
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
    let mut point = POINT::default();
    unsafe {
        GetCursorPos(&mut point)?;
    }
    let menu = unsafe { CreatePopupMenu()? };
    let items = [(GITHUB_COMMAND, w!("GitHub")), (EXIT_COMMAND, w!("Exit"))];
    for (command, label) in items {
        let label: PCWSTR = label;
        if let Err(error) = unsafe { AppendMenuW(menu, MF_STRING, command, label) } {
            if let Err(cleanup_error) = unsafe { DestroyMenu(menu) } {
                tracing::warn!(%cleanup_error, "could not destroy tray menu after menu item creation failed");
            }
            return Err(error);
        }
    }
    unsafe {
        if !SetForegroundWindow(hwnd).as_bool() {
            tracing::debug!("could not activate tray window");
        }
        if !TrackPopupMenu(menu, TPM_RIGHTBUTTON, point.x, point.y, None, hwnd, None).as_bool() {
            tracing::warn!("could not show tray menu");
        }
        if let Err(error) = DestroyMenu(menu) {
            tracing::warn!(%error, "could not destroy tray menu");
        }
    }
    Ok(())
}
