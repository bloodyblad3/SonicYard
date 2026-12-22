use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
};

use thiserror::Error;
use windows::{
    core::{w, Error, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD,
                NIM_DELETE, NOTIFYICONDATAW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
                DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
                GetSystemMetrics, LoadCursorW, LoadImageW, MessageBoxW, PostMessageW,
                PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
                TrackPopupMenu, TranslateMessage, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, MB_ICONERROR,
                MB_OK, MF_CHECKED, MF_STRING, MSG, SM_CXSMICON, SM_CYSMICON, SW_SHOWNORMAL,
                TPM_RIGHTBUTTON, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_COMMAND, WM_DESTROY,
                WM_NULL, WM_RBUTTONUP, WNDCLASSW,
            },
        },
    },
};

const TRAY_MESSAGE: u32 = WM_APP + 1;
const EXIT_COMMAND: usize = 1;
const GITHUB_COMMAND: usize = 2;
const TRAY_ICON_RESOURCE: usize = 2;
const AUTOSTART_COMMAND_ID: usize = 3;
static AUTOSTART_COMMAND_LINE: OnceLock<String> = OnceLock::new();
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
static TRAY_ICON: OnceLock<usize> = OnceLock::new();

#[derive(Debug, Error)]
pub enum TrayError {
    #[error("Windows tray API failed: {0}")]
    Windows(#[from] Error),
    #[error("could not access the Windows startup registry entry: {0}")]
    Registry(#[source] io::Error),
    #[error("could not locate the running executable: {0}")]
    Executable(#[source] io::Error),
    #[error("startup command was already initialized")]
    CommandAlreadyInitialized,
}

pub fn run(
    stopping: Arc<AtomicBool>,
    config: &crate::app::Config,
) -> std::result::Result<(), TrayError> {
    let executable = std::env::current_exe().map_err(TrayError::Executable)?;
    let command_line = crate::startup::command_line(
        &executable,
        &config.application_id,
        config.share_button,
        config.share_cover,
    );
    AUTOSTART_COMMAND_LINE
        .set(command_line)
        .map_err(|_| TrayError::CommandAlreadyInitialized)?;

    let instance = unsafe { GetModuleHandleW(None)? };
    let class_name = w!("SonicYardHiddenWindow");
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    if taskbar_created == 0 {
        return Err(Error::from_win32().into());
    }
    TASKBAR_CREATED
        .set(taskbar_created)
        .map_err(|_| TrayError::CommandAlreadyInitialized)?;
    let cursor = unsafe { LoadCursorW(None, windows::Win32::UI::WindowsAndMessaging::IDC_ARROW)? };
    let icon_width = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(24);
    let icon_height = unsafe { GetSystemMetrics(SM_CYSMICON) }.max(24);
    let icon = HICON(
        unsafe {
            LoadImageW(
                Some(instance.into()),
                PCWSTR(TRAY_ICON_RESOURCE as *const u16),
                IMAGE_ICON,
                icon_width,
                icon_height,
                LR_DEFAULTCOLOR,
            )?
        }
        .0 as _,
    );
    TRAY_ICON
        .set(icon.0 as usize)
        .map_err(|_| TrayError::CommandAlreadyInitialized)?;
    let window_class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        hCursor: cursor,
        lpszClassName: class_name,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(Error::from_win32().into());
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
    let data = notify_icon_data(hwnd, icon);
    if !unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
        let error = Error::from_win32();
        if let Err(error) = unsafe { DestroyWindow(hwnd) } {
            tracing::warn!(%error, "could not destroy tray window after icon registration failed");
        }
        unsafe {
            let _ = DestroyIcon(icon);
        }
        return Err(error.into());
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
                let _ = DestroyIcon(icon);
            }
            return Err(error.into());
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
        let _ = DestroyIcon(icon);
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
        message if TASKBAR_CREATED.get() == Some(&message) => {
            if let Some(icon) = TRAY_ICON.get() {
                let data = notify_icon_data(hwnd, HICON(*icon as _));
                if !unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
                    tracing::error!(
                        "could not restore tray icon after the notification area restarted"
                    );
                }
            }
            LRESULT(0)
        }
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
        WM_COMMAND if wparam.0 & 0xffff == AUTOSTART_COMMAND_ID => {
            if let Err(error) = toggle_autostart() {
                tracing::error!(%error, "could not change automatic startup");
                show_error(hwnd, &error.to_string());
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

fn notify_icon_data(hwnd: HWND, icon: HICON) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: TRAY_MESSAGE,
        hIcon: icon,
        ..Default::default()
    };
    for (slot, unit) in data.szTip.iter_mut().zip("SonicYard".encode_utf16()) {
        *slot = unit;
    }
    data
}

unsafe fn show_menu(hwnd: HWND) -> std::result::Result<(), TrayError> {
    let mut point = POINT::default();
    unsafe {
        GetCursorPos(&mut point)?;
    }
    let autostart_enabled = crate::startup::is_enabled().map_err(TrayError::Registry)?;
    let menu = unsafe { CreatePopupMenu()? };
    let autostart_flags = if autostart_enabled {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };
    let items = [
        (GITHUB_COMMAND, w!("GitHub"), MF_STRING),
        (
            AUTOSTART_COMMAND_ID,
            w!("Run with Windows"),
            autostart_flags,
        ),
        (EXIT_COMMAND, w!("Exit"), MF_STRING),
    ];
    for (command, label, flags) in items {
        let label: PCWSTR = label;
        if let Err(error) = unsafe { AppendMenuW(menu, flags, command, label) } {
            if let Err(cleanup_error) = unsafe { DestroyMenu(menu) } {
                tracing::warn!(%cleanup_error, "could not destroy tray menu after menu item creation failed");
            }
            return Err(error.into());
        }
    }
    unsafe {
        if !SetForegroundWindow(hwnd).as_bool() {
            tracing::debug!("could not activate tray window");
        }
        if !TrackPopupMenu(menu, TPM_RIGHTBUTTON, point.x, point.y, None, hwnd, None).as_bool() {
            tracing::warn!("could not show tray menu");
        }
        if let Err(error) = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0)) {
            tracing::warn!(%error, "could not post the tray-menu dismissal message");
        }
        if let Err(error) = DestroyMenu(menu) {
            tracing::warn!(%error, "could not destroy tray menu");
        }
    }
    Ok(())
}

fn toggle_autostart() -> std::result::Result<(), TrayError> {
    if crate::startup::is_enabled().map_err(TrayError::Registry)? {
        crate::startup::disable().map_err(TrayError::Registry)
    } else {
        let command = AUTOSTART_COMMAND_LINE
            .get()
            .ok_or(TrayError::CommandAlreadyInitialized)?;
        crate::startup::enable(command).map_err(TrayError::Registry)
    }
}

fn show_error(hwnd: HWND, message: &str) {
    let message = HSTRING::from(message);
    unsafe {
        let _ = MessageBoxW(Some(hwnd), &message, w!("SonicYard"), MB_OK | MB_ICONERROR);
    }
}
