#[cfg(not(all(windows, target_arch = "x86_64")))]
compile_error!("Build for Windows x64.");

mod windows;

use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const PACKAGE: &str = "33C30B79.HyperXNGenuity_5.39.0.0_x64__0a78dr3hq0pvt";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Image {
    App,
    Helper,
}

impl Image {
    fn from_name(name: &str) -> Option<Self> {
        if name.eq_ignore_ascii_case("NGenuity2.exe") {
            Some(Self::App)
        } else if name.eq_ignore_ascii_case("NGenuity2Helper.exe") {
            Some(Self::Helper)
        } else {
            None
        }
    }

    fn expected_path(self, package: &Path) -> PathBuf {
        match self {
            Self::App => package.join("NGenuity2.exe"),
            Self::Helper => package
                .join("Assets")
                .join("Native")
                .join("NGenuity2Helper.exe"),
        }
    }

    fn matches(self, package: &Path, actual: &Path) -> bool {
        windows::same_path(&self.expected_path(package), actual)
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Action {
    NoHelper,
    Close(u32),
    Blocked(&'static str),
}

fn decide_cleanup(app_running: bool, unverified: bool, helpers: &[u32]) -> Action {
    if app_running {
        return Action::Blocked("Закройте окно NGENUITY и выйдите из него в области уведомлений.");
    }
    if unverified {
        return Action::Blocked("В сеансе есть процесс NGENUITY с неподтверждённой идентичностью.");
    }
    match helpers {
        [] => Action::NoHelper,
        [pid] => Action::Close(*pid),
        _ => Action::Blocked("Обнаружено несколько помощников. Однозначной цели нет."),
    }
}

fn scan(package: &Path, own: &windows::Identity) -> io::Result<windows::Selection> {
    let found = windows::Selection::scan(package, own)?;
    if found.app_running {
        println!("NGENUITY открыто.");
    }
    for helper in &found.helpers {
        println!("Проверенный помощник NGENUITY запущен. PID {}.", helper.pid);
    }
    for (pid, reason) in &found.unverified {
        println!("PID {pid} пропущен. {reason}.");
    }
    if !found.app_running && found.helpers.is_empty() && found.unverified.is_empty() {
        println!("NGENUITY и помощник отсутствуют в текущем сеансе.");
    }
    Ok(found)
}

fn cleanup(package: &Path, own: &windows::Identity) -> io::Result<bool> {
    let found = scan(package, own)?;
    let pids = found.helper_pids();
    let pid = match decide_cleanup(found.app_running, !found.unverified.is_empty(), &pids) {
        Action::NoHelper => return Ok(true),
        Action::Close(pid) => pid,
        Action::Blocked(reason) => {
            println!("{reason}");
            return Ok(false);
        }
    };

    let original = &found.helpers[0];
    let handle = original.verify_for_close(package, own)?;
    let refreshed = windows::Selection::scan(package, own)?;
    let refreshed_action = decide_cleanup(
        refreshed.app_running,
        !refreshed.unverified.is_empty(),
        &refreshed.helper_pids(),
    );
    if refreshed_action == Action::NoHelper && original.has_exited()? {
        println!("Помощник уже завершился.");
        return Ok(true);
    }
    if refreshed_action != Action::Close(pid) {
        println!("Список процессов изменился. Завершение отменено.");
        return Ok(false);
    }
    handle.close_helper()?;
    println!("Помощник закрыт. PID {pid}.");
    Ok(true)
}

fn usage() {
    println!("hyperx-background-control [status | close-helper]");
    println!("status        Просмотр NGENUITY в текущем сеансе.");
    println!("close-helper  Завершение проверенного помощника после выхода из NGENUITY.");
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let command = args.next();
    if args.next().is_some() {
        usage();
        return ExitCode::from(2);
    }
    let close = match (
        command.is_some(),
        command.as_deref().and_then(|arg| arg.to_str()),
    ) {
        (false, _) | (true, Some("status")) => false,
        (true, Some("close-helper")) => true,
        (true, Some("--help" | "-h")) => {
            usage();
            return ExitCode::SUCCESS;
        }
        _ => {
            usage();
            return ExitCode::from(2);
        }
    };

    let result = windows::program_files().and_then(|folder| {
        let package = folder.join("WindowsApps").join(PACKAGE);
        let own = windows::Identity::current()?;
        if close {
            cleanup(&package, &own)
        } else {
            Ok(scan(&package, &own)?.unverified.is_empty())
        }
    });
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(3),
        Err(error) => {
            eprintln!("Действие не подтверждено. {error}.");
            ExitCode::from(4)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_only_the_expected_image_in_the_pinned_package() {
        let root = PathBuf::from(r"C:\Program Files\WindowsApps").join(PACKAGE);
        let expected = Image::Helper.expected_path(&root);
        assert!(Image::Helper.matches(&root, &expected));
        assert!(Image::Helper.matches(
            &root,
            &PathBuf::from(expected.to_string_lossy().to_ascii_lowercase())
        ));
        for decoy in [
            root.join("NGenuity2Helper.exe"),
            root.join(r"Assets\Native\NGenuity2Helper.exe.backup"),
            root.join(r"Assets\Native\..\Native\NGenuity2Helper.exe"),
            PathBuf::from(r"C:\Users\Public")
                .join(PACKAGE)
                .join(r"Assets\Native\NGenuity2Helper.exe"),
            PathBuf::from(
                r"C:\Program Files\WindowsApps\33C30B79.HyperXNGenuity_5.40.0.0_x64__0a78dr3hq0pvt\Assets\Native\NGenuity2Helper.exe",
            ),
        ] {
            assert!(!Image::Helper.matches(&root, &decoy), "{}", decoy.display());
        }
        assert!(Image::App.matches(&root, &root.join("NGenuity2.exe")));
        assert!(!Image::App.matches(&root, &expected));
    }

    #[test]
    fn recognizes_only_exact_process_names() {
        assert_eq!(Image::from_name("ngenuity2.exe"), Some(Image::App));
        assert_eq!(Image::from_name("NGENUITY2HELPER.exe"), Some(Image::Helper));
        assert_eq!(Image::from_name("NGenuity2Helper.exe.old"), None);
        assert_eq!(Image::from_name("MyNGenuity2.exe"), None);
    }

    #[test]
    fn cleanup_requires_one_verified_helper_and_no_main_process() {
        assert_eq!(decide_cleanup(false, false, &[]), Action::NoHelper);
        assert_eq!(decide_cleanup(false, false, &[42]), Action::Close(42));
        for decision in [
            decide_cleanup(true, false, &[42]),
            decide_cleanup(false, true, &[42]),
            decide_cleanup(false, false, &[42, 43]),
        ] {
            assert!(matches!(decision, Action::Blocked(_)));
        }
    }
}
