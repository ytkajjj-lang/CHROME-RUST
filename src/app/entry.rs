//! CEF sandbox entry point and application process initialization.
use super::*;

mod startup {
    use cef::*;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    wrap_browser_process_handler! {
        struct HostContext { ready: Arc<AtomicBool> }
        impl BrowserProcessHandler {
            fn on_context_initialized(&self) { self.ready.store(true, Ordering::Release); }
        }
    }
    wrap_app! {
        struct HostApp { ready: Arc<AtomicBool> }
        impl App {
            fn browser_process_handler(&self) -> Option<BrowserProcessHandler> { Some(HostContext::new(self.ready.clone())) }
        }
    }
    pub fn engine_app(ready: Arc<AtomicBool>) -> cef::App {
        HostApp::new(ready)
    }
}
fn run_browser(args: &cef::MainArgs, sandbox_info: *mut u8) -> AppResult<i32> {
    let config = Config::parse()?;
    let _lock = lock_profile(&config.profile)?;
    let cef_root = config.profile.join("CEF");
    std::fs::create_dir_all(&cef_root)?;
    let cef_root = cef_root
        .to_str()
        .ok_or("Путь профиля не является корректной Unicode-строкой")?;
    let settings = cef::Settings {
        no_sandbox: 0,
        multi_threaded_message_loop: 0,
        external_message_pump: 0,
        command_line_args_disabled: 1,
        root_cache_path: cef::CefString::from(cef_root),
        cache_path: cef::CefString::from(cef_root),
        persist_session_cookies: 0,
        log_severity: cef::LogSeverity::DISABLE,
        ..Default::default()
    };
    // SAFETY: the owning main/browser thread initializes DPI before creating HWNDs.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut handler = startup::engine_app(ready.clone());
    if cef::initialize(
        Some(args),
        Some(&settings),
        Some(&mut handler),
        sandbox_info,
    ) == 0
    {
        // CefInitialize may return false for a normal early exit/relaunch.
        // Match upstream cefsimple: immediately release our profile lock and return
        // CEF's exit code without calling other CEF functions or blocking in a dialog.
        return Ok(cef::get_exit_code());
    }
    let init_started = Instant::now();
    while !ready.load(std::sync::atomic::Ordering::Acquire) {
        cef::do_message_loop_work();
        if init_started.elapsed() > Duration::from_secs(30) {
            drop(handler);
            cef::shutdown();
            return Err("CEF не завершил инициализацию профиля за 30 секунд".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    let mut app = match App::new(config) {
        Ok(app) => app,
        Err(e) => {
            drop(handler);
            cef::shutdown();
            return Err(e);
        }
    };
    app.pump();
    drop(app);
    drop(handler);
    cef::shutdown();
    Ok(0)
}

/// Entry point required by CEF's matching sandbox-enabled bootstrap.exe.
/// Renderer/GPU processes exit through ExecuteProcess, before accessing host state.
///
/// # Safety
/// The matching CEF bootstrap must call this function using its documented
/// Windows ABI and valid HINSTANCE and sandbox_info pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn RunWinMain(
    instance: cef::sys::HINSTANCE,
    _command_line: *mut u16,
    _command_show: i32,
    sandbox_info: *mut u8,
    _version_info: *mut std::ffi::c_void,
) -> i32 {
    if sandbox_info.is_null() {
        show_error(
            None,
            "Chrome-Rust требует оригинальный CEF bootstrap 158.0.7 с Chromium sandbox.",
        );
        return 2;
    }
    let result = std::panic::catch_unwind(|| -> AppResult<i32> {
        let _ = cef::api_hash(cef::sys::CEF_API_VERSION_LAST, 0);
        let args = cef::MainArgs { instance };
        let code = cef::execute_process(Some(&args), None, sandbox_info);
        if code >= 0 {
            return Ok(code);
        }
        run_browser(&args, sandbox_info)
    });
    match result {
        Ok(Ok(code)) => code,
        Ok(Err(e)) => {
            show_error(None, &e.to_string());
            1
        }
        Err(_) => {
            show_error(None, "Непредвиденная ошибка браузера.");
            1
        }
    }
}
