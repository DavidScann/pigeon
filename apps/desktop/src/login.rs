//! Facebook's own login page, in a process of its own: a web view needs GTK's or Cocoa's loop, and the
//! window has GPUI's. The password is typed into the page and never read here. Only the resulting session
//! cookies leave, through a pipe that nobody but the app holds; the page's own storage is never written.

use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    window::WindowBuilder,
};
use wry::WebViewBuilder;
use zeroize::Zeroizing;

/// What the app starts itself with to show the page.
pub const ARGUMENT: &str = "--log-in";
const PAGE: &str = "https://www.facebook.com/login/";
const SITE: &str = "https://www.facebook.com/";
const LONGEST: u64 = 64 * 1024;

/// This program once more. On Linux an update can have put another file in its place while it runs, or taken it away:
/// what runs is still found there.
fn again() -> std::io::Result<Command> {
    let own = std::env::current_exe()?;
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let mut program = Command::new("/proc/self/exe");
        program.arg0(own.file_name().unwrap_or(own.as_os_str()));
        Ok(program)
    }
    #[cfg(not(target_os = "linux"))]
    Ok(Command::new(own))
}

/// Shows the page and waits until the person is signed in or closed it. Never call it on the window's thread.
pub fn show() -> Result<Option<Zeroizing<String>>, &'static str> {
    let mut page = again().map_err(|_| "start")?.arg(ARGUMENT).stdin(Stdio::null()).stdout(Stdio::piped()).spawn().map_err(|_| "start")?;
    let mut cookies = Zeroizing::new(String::new());
    let read = page.stdout.take().ok_or("start")?.take(LONGEST).read_to_string(&mut cookies);
    let ended = page.wait().map_err(|_| "page")?;
    if !ended.success() || read.is_err() { return Err("page"); }
    Ok(Some(cookies).filter(|cookies| !cookies.is_empty()))
}

/// The process with the page. Ends with the cookies on its output, or with nothing when it was closed.
pub fn run() -> anyhow::Result<()> {
    let events = EventLoop::new();
    let window = WindowBuilder::new().with_title("Log in with Facebook").with_inner_size(LogicalSize::new(480., 760.)).build(&events)?;
    let page = WebViewBuilder::new().with_incognito(true).with_url(PAGE);
    #[cfg(not(target_os = "linux"))]
    let page = page.build(&window)?;
    #[cfg(target_os = "linux")]
    let page = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        page.build_gtk(window.default_vbox().ok_or_else(|| anyhow::anyhow!("no place for the page"))?)?
    };
    events.run(move |event, _, next| {
        *next = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(400));
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => *next = ControlFlow::Exit,
            Event::NewEvents(_) => {
                // Cookies can appear before a two-factor step ends, so wait until those pages are left.
                if !page.url().is_ok_and(|url| finished(&url)) { return; }
                let Ok(cookies) = page.cookies_for_url(SITE) else { return };
                if !["c_user", "xs", "datr"].iter().all(|name| cookies.iter().any(|cookie| cookie.name() == *name)) { return; }
                let header: Vec<String> = cookies.iter().map(|cookie| format!("{}={}", cookie.name(), cookie.value())).collect();
                let header = Zeroizing::new(header.join("; "));
                window.set_visible(false);
                let told = std::io::stdout().write_all(header.as_bytes()).and_then(|()| std::io::stdout().flush());
                *next = ControlFlow::ExitWithCode(told.is_err().into());
            }
            _ => {}
        }
    })
}

/// Whether this is a page of Facebook that one sees only after signing in.
fn finished(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if host != "facebook.com" && !host.ends_with(".facebook.com") { return false; }
    let first = path.split(['/', '?', '#', '.']).next().unwrap_or_default().to_ascii_lowercase();
    !["login", "checkpoint", "two_step_verification", "two_factor", "recover", "auth_platform", "confirmemail", "device-based"].contains(&first.as_str())
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn it_starts_itself_although_its_file_is_gone() {
        const COPY: &str = "PIGEON_TEST_COPY";
        if std::env::var_os(COPY).is_some() {
            std::fs::remove_file(std::env::current_exe().unwrap()).unwrap();
            assert!(super::again().unwrap().arg("--list").env_remove(COPY).stdout(std::process::Stdio::null()).status().unwrap().success());
            return;
        }
        let copy = std::env::temp_dir().join(format!("pigeon-again-{}", std::process::id()));
        std::fs::copy(std::env::current_exe().unwrap(), &copy).unwrap();
        let ran = std::process::Command::new(&copy).args(["--exact", "login::tests::it_starts_itself_although_its_file_is_gone"]).env(COPY, "1").output().unwrap();
        assert!(ran.status.success() && !copy.exists(), "{}", String::from_utf8_lossy(&ran.stdout));
    }

    use super::finished;

    #[test]
    fn only_a_page_of_facebook_past_the_sign_in_counts() {
        for url in ["https://www.facebook.com/", "https://www.facebook.com/?sk=welcome", "https://facebook.com", "https://m.facebook.com/home.php"] {
            assert!(finished(url), "{url}");
        }
        for url in ["https://www.facebook.com/login/", "https://www.facebook.com/login.php?next=x", "https://www.facebook.com/checkpoint/1",
            "https://www.facebook.com/two_step_verification/authentication/", "https://facebook.com.example/", "https://evilfacebook.com/",
            "http://www.facebook.com/", "about:blank", ""] {
            assert!(!finished(url), "{url}");
        }
    }
}
