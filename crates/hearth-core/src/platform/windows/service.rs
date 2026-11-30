//! Running as a Windows service: the service control manager starts Hearth, asks it to stop
//! and is told how it goes. `hearth service install` sets the service up: a virtual account
//! (`NT SERVICE\<name>`, no password), started with the machine, restarted after a crash, its
//! data folder readable only by it and administrators. Start and stop also go to the Event Log.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, LookupAccountNameW, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SID_NAME_USE, SetFileSecurityW};
use windows::Win32::System::EventLog::{DeregisterEventSource, EVENTLOG_ERROR_TYPE, EVENTLOG_INFORMATION_TYPE, RegisterEventSourceW, ReportEventW};
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows_service::service::{
    ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo,
    ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult, ServiceStatusHandle};
use windows_service::service_manager::{ServiceManager as Scm, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};

use crate::platform::{Service, ServiceSpec};

type StopFn = Box<dyn Fn() + Send + Sync>;
static STOP: OnceLock<Mutex<Vec<StopFn>>> = OnceLock::new();
#[allow(clippy::type_complexity)]
static MAIN: Mutex<Option<(String, Box<dyn FnOnce() + Send>)>> = Mutex::new(None);
static STATUS: OnceLock<ServiceStatusHandle> = OnceLock::new();
/// How long the program has to end after a stop request before the service ends it.
const STOP_WAIT: Duration = Duration::from_secs(20);

fn set_status(state: ServiceState, code: u32) {
    let Some(h) = STATUS.get() else { return };
    let _ = h.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: if state == ServiceState::Running { ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN } else { ServiceControlAccept::empty() },
        exit_code: ServiceExitCode::Win32(code),
        checkpoint: 0,
        wait_hint: if state == ServiceState::StopPending { STOP_WAIT } else { Duration::ZERO },
        process_id: None,
    });
}

/// A line in the Event Log (Application, source = the service's name).
pub fn event_log(source: &str, error: bool, text: &str) {
    unsafe {
        let Ok(h) = RegisterEventSourceW(PCWSTR::null(), &HSTRING::from(source)) else { return };
        let msg = HSTRING::from(text);
        let strings = [PCWSTR(msg.as_ptr())];
        let kind = if error { EVENTLOG_ERROR_TYPE } else { EVENTLOG_INFORMATION_TYPE };
        let _ = ReportEventW(h, kind, 0, 1, None, 0, Some(&strings), None);
        let _ = DeregisterEventSource(h);
    }
}

define_windows_service!(ffi_service_main, service_main);

fn service_main(_args: Vec<OsString>) {
    let Some((name, main)) = MAIN.lock().unwrap().take() else { return };
    let source = name.clone();
    let handler = move |c: ServiceControl| match c {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            set_status(ServiceState::StopPending, 0);
            if let Some(fs) = STOP.get() {
                for f in fs.lock().unwrap().iter() {
                    f();
                }
            }
            // a program that doesn't end by itself (the bridge runs until stopped) is ended
            let source = source.clone();
            let _ = std::thread::Builder::new().name("service-stop".into()).spawn(move || {
                std::thread::sleep(if STOP.get().is_some_and(|f| !f.lock().unwrap().is_empty()) { STOP_WAIT } else { Duration::from_millis(500) });
                event_log(&source, false, &format!("{source} stopped"));
                set_status(ServiceState::Stopped, 0);
                std::process::exit(0);
            });
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let Ok(status) = service_control_handler::register(&name, handler) else { return };
    let _ = STATUS.set(status);
    set_status(ServiceState::Running, 0);
    event_log(&name, false, &format!("{name} started"));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(main));
    event_log(&name, r.is_err(), &format!("{name} stopped{}", if r.is_err() { " after an error" } else { "" }));
    set_status(ServiceState::Stopped, if r.is_err() { 1 } else { 0 });
}

fn scm(access: ServiceManagerAccess) -> Result<Scm> {
    Scm::local_computer(None::<&str>, access).context("the service manager (run this as administrator)")
}

/// Only SYSTEM, administrators and the service's own account may use the folder (and what is
/// created in it later).
fn secure_dir(dir: &Path, account: &str) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    unsafe {
        let (mut sid_len, mut dom_len, mut use_) = (0u32, 0u32, SID_NAME_USE::default());
        let acc = HSTRING::from(account);
        let _ = LookupAccountNameW(PCWSTR::null(), &acc, None, &mut sid_len, None, &mut dom_len, &mut use_);
        let mut sid = vec![0u8; sid_len as usize];
        let mut dom = vec![0u16; dom_len as usize + 1];
        LookupAccountNameW(PCWSTR::null(), &acc, Some(PSID(sid.as_mut_ptr().cast())), &mut sid_len, Some(PWSTR(dom.as_mut_ptr())), &mut dom_len, &mut use_)
            .with_context(|| format!("no account {account}"))?;
        let mut s = PWSTR::null();
        ConvertSidToStringSidW(PSID(sid.as_mut_ptr().cast()), &mut s)?;
        let sid_str = s.to_string().unwrap_or_default();
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        let sddl = format!("D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{sid_str})");
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(sddl), SDDL_REVISION_1, &mut sd, None)?;
        let w: Vec<u16> = dir.as_os_str().encode_wide_vec();
        let r = SetFileSecurityW(PCWSTR(w.as_ptr()), DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, sd);
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        r.ok().with_context(|| format!("limiting access to {}", dir.display()))?;
    }
    Ok(())
}

trait EncodeWide {
    fn encode_wide_vec(&self) -> Vec<u16>;
}

impl EncodeWide for OsStr {
    fn encode_wide_vec(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain(Some(0)).collect()
    }
}

pub struct ServiceManager;

impl Service for ServiceManager {
    fn on_stop(&self, f: Box<dyn Fn() + Send + Sync>) {
        STOP.get_or_init(Default::default).lock().unwrap().push(f);
    }

    fn run(&self, name: &str, main: Box<dyn FnOnce() + Send>) {
        *MAIN.lock().unwrap() = Some((name.to_string(), main));
        // Started by the service manager: this blocks until the service has stopped. Started
        // from a console it fails at once, and the program runs directly.
        if service_dispatcher::start(name, ffi_service_main).is_err() {
            if let Some((_, main)) = MAIN.lock().unwrap().take() {
                main();
            }
        }
    }

    fn install(&self, spec: &ServiceSpec) -> Result<()> {
        let m = scm(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)?;
        let account = format!("NT SERVICE\\{}", spec.name);
        // already there (an update over an installed Hearth): kept as it is
        if m.open_service(&spec.name, ServiceAccess::QUERY_STATUS).is_ok() {
            if let Some(d) = &spec.data_dir {
                secure_dir(d, &account)?;
            }
            return Ok(());
        }
        let info = ServiceInfo {
            name: OsString::from(&spec.name),
            display_name: OsString::from(&spec.display_name),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: std::env::current_exe()?,
            launch_arguments: spec.args.iter().map(OsString::from).collect(),
            dependencies: vec![],
            account_name: Some(OsString::from(&account)),
            account_password: None,
        };
        let s = m.create_service(&info, ServiceAccess::CHANGE_CONFIG | ServiceAccess::START).with_context(|| format!("creating the service {}", spec.name))?;
        s.set_description(&spec.description)?;
        // restarted after a crash (and after a bridge update, which ends the program)
        let restart = ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(3) };
        s.update_failure_actions(ServiceFailureActions {
            reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(3600)),
            reboot_msg: None,
            command: None,
            actions: Some(vec![restart.clone(), restart.clone(), restart]),
        })?;
        s.set_failure_actions_on_non_crash_failures(true)?;
        if let Some(d) = &spec.data_dir {
            secure_dir(d, &account)?;
        }
        Ok(())
    }

    fn uninstall(&self, name: &str) -> Result<()> {
        let m = scm(ServiceManagerAccess::CONNECT)?;
        let s = m.open_service(name, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE).with_context(|| format!("no service {name}"))?;
        if s.query_status()?.current_state != ServiceState::Stopped {
            let _ = s.stop();
        }
        s.delete().map_err(|e| anyhow!("removing the service {name}: {e}"))
    }

    fn start(&self, name: &str) -> Result<()> {
        let m = scm(ServiceManagerAccess::CONNECT)?;
        m.open_service(name, ServiceAccess::START)?.start(&[] as &[&OsStr]).with_context(|| format!("starting {name}"))
    }

    fn stop(&self, name: &str) -> Result<()> {
        let m = scm(ServiceManagerAccess::CONNECT)?;
        m.open_service(name, ServiceAccess::STOP)?.stop().with_context(|| format!("stopping {name}"))?;
        Ok(())
    }

    fn log_event(&self, source: &str, error: bool, text: &str) {
        event_log(source, error, text)
    }
}
