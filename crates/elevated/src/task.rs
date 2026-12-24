//! A visible, on-demand Scheduler task, scoped to one interactive user.
//! Its executable and working directory always point into Program Files.
use crate::{
    identity::{Identity, installed_path},
    trust::path_text,
};
use anyhow::{Context, Result, ensure};
use std::path::Path;
use windows::{
    Win32::{
        Foundation::{VARIANT_FALSE, VARIANT_TRUE},
        System::{Com::*, TaskScheduler::*, Variant::VARIANT},
    },
    core::{BSTR, Interface},
};

const FOLDER: &str = r"\Winshot Rust";
const FOLDER_SECURITY: &str = "O:BAG:BAD:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGX;;;AU)";

fn task_name(sid: &str) -> BSTR {
    BSTR::from(format!("Run as administrator {sid}").as_str())
}
fn security(sid: &str) -> String {
    format!("O:BAG:BAD:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGX;;;{sid})")
}
fn arguments(app: &Path, sid: &str) -> Result<String> {
    Ok(format!("--serve \"{}\" {sid}", path_text(app)?))
}

struct Com;
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
fn scheduler<T>(run: impl FnOnce(&ITaskService) -> Result<T>) -> Result<T> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _com = Com;
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let empty = VARIANT::default();
        service
            .Connect(&empty, &empty, &empty, &empty)
            .context("Cannot connect to Windows Task Scheduler")?;
        run(&service)
    }
}

fn definition(service: &ITaskService, me: &Identity, app: &Path) -> Result<ITaskDefinition> {
    let path = installed_path()?;
    unsafe {
        let def = service.NewTask(0)?;
        def.RegistrationInfo()?.SetDescription(&BSTR::from("Winshot shortcuts, recording effects and scroll capture in administrator windows. Started on demand by Winshot."))?;
        let user = def.Principal()?;
        user.SetUserId(&BSTR::from(&me.sid))?;
        user.SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)?;
        user.SetRunLevel(TASK_RUNLEVEL_HIGHEST)?;
        let settings = def.Settings()?;
        settings.SetEnabled(VARIANT_TRUE)?;
        settings.SetAllowDemandStart(VARIANT_TRUE)?;
        settings.SetDisallowStartIfOnBatteries(VARIANT_FALSE)?;
        settings.SetStopIfGoingOnBatteries(VARIANT_FALSE)?;
        settings.SetExecutionTimeLimit(&BSTR::from("PT0S"))?;
        // There can be several interactive sessions for one user. The
        // single-instance pipe chooses exactly one helper per session.
        settings.SetMultipleInstances(TASK_INSTANCES_PARALLEL)?;
        let action: IExecAction = def.Actions()?.Create(TASK_ACTION_EXEC)?.cast()?;
        action.SetPath(&BSTR::from(path_text(&path)?))?;
        action.SetWorkingDirectory(&BSTR::from(path_text(path.parent().unwrap())?))?;
        action.SetArguments(&BSTR::from(arguments(app, &me.sid)?))?;
        Ok(def)
    }
}

fn matches(def: &ITaskDefinition, me: &Identity, app: Option<&Path>) -> Result<bool> {
    let path = installed_path()?;
    unsafe {
        let actions = def.Actions()?;
        let mut count = 0;
        actions.Count(&mut count)?;
        if count != 1 {
            return Ok(false);
        }
        def.Triggers()?.Count(&mut count)?;
        if count != 0 {
            return Ok(false);
        }
        let principal = def.Principal()?;
        let mut level = TASK_RUNLEVEL_LUA;
        let mut logon = TASK_LOGON_NONE;
        principal.RunLevel(&mut level)?;
        principal.LogonType(&mut logon)?;
        if level != TASK_RUNLEVEL_HIGHEST || logon != TASK_LOGON_INTERACTIVE_TOKEN {
            return Ok(false);
        }
        let action: IExecAction = actions.get_Item(1)?.cast()?;
        let mut exe = BSTR::new();
        let mut dir = BSTR::new();
        let mut args = BSTR::new();
        action.Path(&mut exe)?;
        action.WorkingDirectory(&mut dir)?;
        action.Arguments(&mut args)?;
        if !exe.to_string().eq_ignore_ascii_case(path_text(&path)?)
            || !dir
                .to_string()
                .eq_ignore_ascii_case(path_text(path.parent().unwrap())?)
        {
            return Ok(false);
        }
        let text = args.to_string();
        Ok(match app {
            Some(app) => text.eq_ignore_ascii_case(&arguments(app, &me.sid)?),
            None => text.starts_with("--serve \"") && text.ends_with(&format!("\" {}", me.sid)),
        })
    }
}

pub(crate) fn register(me: &Identity, app: &Path) -> Result<()> {
    scheduler(|service| unsafe {
        let folder = service.GetFolder(&BSTR::from(FOLDER)).or_else(|_| {
            service.GetFolder(&BSTR::from("\\"))?.CreateFolder(
                &BSTR::from(&FOLDER[1..]),
                &VARIANT::from(BSTR::from(FOLDER_SECURITY)),
            )
        })?;
        let def = definition(service, me, app)?;
        ensure!(
            matches(&def, me, Some(app))?,
            "Invalid Winshot task definition"
        );
        folder.RegisterTaskDefinition(
            &task_name(&me.sid),
            &def,
            TASK_CREATE_OR_UPDATE.0 | TASK_DONT_ADD_PRINCIPAL_ACE.0,
            &VARIANT::from(BSTR::from(&me.sid)),
            &VARIANT::default(),
            TASK_LOGON_INTERACTIVE_TOKEN,
            &VARIANT::from(BSTR::from(security(&me.sid))),
        )?;
        Ok(())
    })
}

pub(crate) fn installed(me: &Identity, app: Option<&Path>) -> Result<bool> {
    if !installed_path()?.is_file() {
        return Ok(false);
    }
    scheduler(|service| unsafe {
        let Ok(folder) = service.GetFolder(&BSTR::from(FOLDER)) else {
            return Ok(false);
        };
        let Ok(task) = folder.GetTask(&task_name(&me.sid)) else {
            return Ok(false);
        };
        Ok((app.is_none() || task.Enabled()?.as_bool()) && matches(&task.Definition()?, me, app)?)
    })
}
pub(crate) fn launch(me: &Identity, app: &Path) -> Result<()> {
    scheduler(|service| unsafe {
        let task = service
            .GetFolder(&BSTR::from(FOLDER))?
            .GetTask(&task_name(&me.sid))?;
        ensure!(
            task.Enabled()?.as_bool() && matches(&task.Definition()?, me, Some(app))?,
            "The administrator task needs repair"
        );
        task.RunEx(
            &VARIANT::default(),
            TASK_RUN_USE_SESSION_ID.0,
            me.session.try_into()?,
            &BSTR::new(),
        )
        .context("Could not start Winshot's administrator task")?;
        Ok(())
    })
}

/// Returns true only when no account still needs the protected copy.
pub(crate) fn remove(me: &Identity) -> Result<bool> {
    scheduler(|service| unsafe {
        let folder = service.GetFolder(&BSTR::from(FOLDER))?;
        let name = task_name(&me.sid);
        let task = folder.GetTask(&name)?;
        ensure!(
            matches(&task.Definition()?, me, None)?,
            "Refusing to remove a different task"
        );
        folder.DeleteTask(&name, 0)?;
        if folder.GetTasks(TASK_ENUM_HIDDEN.0)?.Count()? != 0 {
            return Ok(false);
        }
        let _ = service
            .GetFolder(&BSTR::from("\\"))?
            .DeleteFolder(&BSTR::from(&FOLDER[1..]), 0);
        Ok(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_arguments_pin_one_user_and_one_local_app() {
        let sid = "S-1-5-21-123";
        let app = Path::new(r"C:\Local Programs\Winshot Rust\Winshot.exe");
        assert_eq!(
            arguments(app, sid).unwrap(),
            r#"--serve "C:\Local Programs\Winshot Rust\Winshot.exe" S-1-5-21-123"#
        );
        assert!(!security(sid).contains(";;;AU)"));
        assert!(security(sid).contains(&format!("(A;;GRGX;;;{sid})")));
        assert_ne!(task_name(sid), task_name("S-1-5-21-124"));
    }
    // Constructs a definition in memory only, never registers or runs it.
    #[test]
    #[ignore = "requires Windows Task Scheduler service"]
    fn in_memory_task_has_no_triggers_and_pins_the_installation() {
        let me = Identity::current().unwrap();
        let app = Path::new(r"C:\Users\Alice\Local Programs\Winshot Rust\Winshot.exe");
        scheduler(|service| {
            let d = definition(service, &me, app)?;
            assert!(matches(&d, &me, Some(app))?);
            assert!(matches(&d, &me, None)?);
            assert!(!matches(&d, &me, Some(Path::new(r"D:\Winshot.exe")))?);
            unsafe {
                d.Actions()?.Create(TASK_ACTION_EXEC)?;
            }
            assert!(!matches(&d, &me, None)?);
            Ok(())
        })
        .unwrap();
    }
}
