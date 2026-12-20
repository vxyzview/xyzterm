//! Port of `proot/src/main/cpp/cli/proot.c` and `proot.h`: proot's own
//! command-line interface, the option table and the handlers that fill the
//! [`Config`] of `cli-rs`.
//!
//! The C threads a `Tracee *` through every handler; here the state they
//! touch is the [`Config`] (`rootfs`, `user_bindings`, `cwd`, `qemu`,
//! `verbose`, `kill_on_exit`, `extensions`, `notes`), the environment (for
//! `$HOME` and `$PATH`), and the [`Host`] a path is resolved against
//! ([`path_canon_rs::Host`], as `canonicalize()` needs).

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use crate::{
    Argument, Cli, Config, ExtensionRequest, Extensions, Option, Severity, Status,
    parse_integer_option, print_version,
};
use extension_rs::ExtensionEvent;
use path_canon_rs::Host;

/// The end of an option list (the C's `END_OF_OPTIONS`).
pub const END_OF_OPTIONS: Option = Option {
    class: "",
    handler: |_, _, _| 0,
    description: "",
    detail: "",
    arguments: &[],
};

/// The host rootfs the `-q` option binds to `/host-rootfs`, `HOST_ROOTFS`.
pub const HOST_ROOTFS: &str = "/host-rootfs";

/// The bindings `-R` adds, after `-r` (the C's `recommended_bindings`).
pub const RECOMMENDED_BINDINGS: &[&str] = &[
    "/etc/host.conf",
    "/etc/hosts",
    "/etc/hosts.equiv",
    "/etc/mtab",
    "/etc/netgroup",
    "/etc/networks",
    "/etc/passwd",
    "/etc/group",
    "/etc/nsswitch.conf",
    "/etc/resolv.conf",
    "/etc/localtime",
    "/dev/",
    "/sys/",
    "/proc/",
    "/tmp/",
    "/run/",
    "/var/run/dbus/system_bus_socket",
    "$HOME",
    "*path*",
];

/// The bindings `-S` adds, after `-r` (the C's `recommended_su_bindings`).
pub const RECOMMENDED_SU_BINDINGS: &[&str] = &[
    "/etc/host.conf",
    "/etc/hosts",
    "/etc/nsswitch.conf",
    "/etc/resolv.conf",
    "/dev/",
    "/sys/",
    "/proc/",
    "/tmp/",
    "/run/shm",
    "$HOME",
    "*path*",
];

/// What a handler can see besides the [`Config`]: the environment the C
/// reads with `getenv()`, and the host the paths are canonicalized against.
#[derive(Default)]
pub struct Environment {
    /// The variables, e.g. HOME and PATH.
    pub vars: BTreeMap<String, String>,
}

impl Environment {
    /// An environment from `KEY=VALUE` pairs, the last one winning.
    pub fn from_vars<I, S>(vars: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut map = BTreeMap::new();
        for var in vars {
            let var = var.as_ref();
            if let Some(eq) = var.find('=') {
                map.insert(var[..eq].to_string(), var[eq + 1..].to_string());
            }
        }
        Self { vars: map }
    }

    /// `getenv(name)`.
    pub fn get(&self, name: &str) -> ::core::option::Option<&str> {
        self.vars.get(name).map(String::as_str)
    }

    /// `expand_front_variable()` over the environment.
    pub fn expand(&self, string: &str) -> String {
        let environment: Vec<(String, String)> = self
            .vars
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        crate::expand_front_variable(string, &environment)
    }
}

/// What the option handlers do to the file system: the C's `realpath2()` and
/// `getcwd2()`. The whole-app runtime provides the real one; a test can
/// answer with a fake.
pub trait ProotFs {
    /// `realpath2(tracee, resolved, input, deref_final)`: the canonical host
    /// path, or -errno.
    fn realpath2(&mut self, path: &[u8], deref_final: bool) -> Result<Vec<u8>, i32>;
    /// `getcwd2(tracee, path)`.
    fn getcwd2(&mut self) -> Result<Vec<u8>, i32>;
}

/// The host file system, as the CLI reaches it while no tracee exists:
/// [`path_rs::port::realpath2`] and this process's cwd.
#[derive(Default)]
pub struct LiveFs;

impl ProotFs for LiveFs {
    fn realpath2(&mut self, path: &[u8], deref_final: bool) -> Result<Vec<u8>, i32> {
        path_rs::port::realpath2(path, deref_final)
    }

    fn getcwd2(&mut self) -> Result<Vec<u8>, i32> {
        use std::os::unix::ffi::OsStrExt;
        std::env::current_dir()
            .map(|path| path.as_os_str().as_bytes().to_vec())
            .map_err(|error| -error.raw_os_error().unwrap_or(0))
    }
}

/// The state a handler works on: the [`Config`], the [`Environment`], and
/// the tracee's extensions (the C's `tracee->extensions`).
pub struct ProotState {
    /// The configuration being built.
    pub config: Config,
    /// The environment.
    pub environment: Environment,
    /// The extensions initialized by the options, in the C's list order
    /// (most recently initialized first, as the C inserts at the head).
    pub extensions: Extensions,
    /// What the handlers reach the file system through.
    pub fs: Box<dyn ProotFs>,
}

impl ProotState {
    /// A state for `tool_name` with no extension yet.
    pub fn new(tool_name: &str, environment: Environment, fs: Box<dyn ProotFs>) -> Self {
        Self {
            config: Config::new(tool_name),
            environment,
            extensions: Extensions::new(),
            fs,
        }
    }
}

/// The handler signature proot uses: it needs more than the [`Config`].
pub type ProotHandler = fn(&mut ProotState, value: ::core::option::Option<&str>) -> Status;

/// One proot option: the `cli-rs` [`Option`] shape, but with a
/// [`ProotHandler`].
#[derive(Clone, Copy)]
pub struct ProotOption {
    /// The section of the usage this option is printed in.
    pub class: &'static str,
    /// What the option does.
    pub handler: ProotHandler,
    /// The one-line description.
    pub description: &'static str,
    /// The long description, printed by the detailed usage.
    pub detail: &'static str,
    /// The aliases, terminated by an alias with an empty name.
    pub arguments: &'static [Argument],
}

impl crate::UsageOption for ProotOption {
    fn class(&self) -> &'static str {
        self.class
    }
    fn arguments(&self) -> &'static [Argument] {
        self.arguments
    }
    fn description(&self) -> &'static str {
        self.description
    }
    fn detail(&self) -> &'static str {
        self.detail
    }
}

/// `new_binding(tracee, host, guest, true)`: remember a binding the user
/// asked for. The host path is canonicalized with `realpath2()` so the
/// stored binding matches the host paths the kernel reports (e.g. through
/// `/proc/<pid>/fd`); `/proc/self/...` stays as written so the kernel resolves
/// it per tracee. A missing host is a warning (unless
/// PROOT_IGNORE_MISSING_BINDINGS) and fails the option, as the C's NULL
/// return does.
fn new_binding(
    state: &mut ProotState,
    host: &str,
    guest: ::core::option::Option<&str>,
    must_exist: bool,
) -> Status {
    const PATH_MAX: usize = path_string_rs::PATH_MAX;

    // /proc/self is special: the kernel resolves it at syscall time,
    // relative to the tracee, never realpath(3) at init time relative to
    // proot.
    let is_proc_self = host.starts_with("/proc/self")
        && matches!(host.as_bytes().get("/proc/self".len()), None | Some(b'/'));
    let host_path = if is_proc_self {
        if host.len() >= PATH_MAX {
            if must_exist
                && state
                    .environment
                    .get("PROOT_IGNORE_MISSING_BINDINGS")
                    .is_none()
            {
                state.config.note(
                    crate::Severity::Warning,
                    crate::Origin::Internal,
                    format!(
                        "can't sanitize binding \"{host}\": {}",
                        replace_rs::strerror(36) // -ENAMETOOLONG
                    ),
                );
            }
            return -1;
        }
        host.as_bytes().to_vec()
    } else {
        match state.fs.realpath2(host.as_bytes(), true) {
            Ok(path) => path,
            Err(status) => {
                if must_exist
                    && state
                        .environment
                        .get("PROOT_IGNORE_MISSING_BINDINGS")
                        .is_none()
                {
                    state.config.note(
                        crate::Severity::Warning,
                        crate::Origin::Internal,
                        format!(
                            "can't sanitize binding \"{host}\": {}",
                            replace_rs::strerror(-status)
                        ),
                    );
                }
                return -1;
            }
        }
    };

    // Symmetric binding? The C defaults the guest side to the *raw* host
    // argument (before canonicalization), then resolves it relative to the
    // working directory when it is not absolute.
    let guest = guest.unwrap_or(host);
    let guest_path = if guest.starts_with('/') {
        guest.to_string()
    } else {
        let base = match state.fs.getcwd2() {
            Ok(cwd) => String::from_utf8_lossy(&cwd).into_owned(),
            Err(status) => {
                state.config.note(
                    crate::Severity::Warning,
                    crate::Origin::Internal,
                    format!(
                        "can't sanitize binding \"{guest}\": {}",
                        replace_rs::strerror(-status)
                    ),
                );
                return -1;
            }
        };
        match path_string_rs::join_paths(&[Some(&base), Some(guest)]) {
            Ok(path) => path,
            Err(status) => {
                state.config.note(
                    crate::Severity::Warning,
                    crate::Origin::System,
                    format!(
                        "can't sanitize binding \"{guest}\": {}",
                        replace_rs::strerror(-status)
                    ),
                );
                return -1;
            }
        }
    };

    state.config.user_bindings.push((
        String::from_utf8_lossy(&host_path).into_owned(),
        Some(guest_path),
    ));
    0
}

/// `handle_option_r()`: `chroot $PATH` is `mount --bind $PATH /`.
pub fn handle_option_r(state: &mut ProotState, value: ::core::option::Option<&str>) -> Status {
    let value = value.unwrap_or("");
    let status = new_binding(state, value, Some("/"), true);
    if status < 0 {
        return status;
    }
    state.config.rootfs = Some(value.to_string());
    0
}

/// `handle_option_b()`: `-b host[:guest]`.
pub fn handle_option_b(state: &mut ProotState, value: ::core::option::Option<&str>) -> Status {
    let value = value.unwrap_or("");
    // The C ignores new_binding()'s status here: a missing host path is
    // only a warning, the launch proceeds.
    let _ = match value.split_once(':') {
        Some((host, guest)) => new_binding(state, host, Some(guest), true),
        None => new_binding(state, value, None, true),
    };
    0
}

/// `handle_option_q()`: split `command` on spaces, like the C's loop, then
/// bind the host rootfs and hide `/etc/ld.so.preload`.
pub fn handle_option_q(state: &mut ProotState, value: ::core::option::Option<&str>) -> Status {
    let value = value.unwrap_or("");
    // The C's split: runs of spaces, no empty words, no trailing word.
    let words: Vec<String> = value
        .split(' ')
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    state.config.qemu = Some(words);
    state
        .config
        .user_bindings
        .push(("/".to_string(), Some(HOST_ROOTFS.to_string())));
    state.config.user_bindings.push((
        "/dev/null".to_string(),
        Some("/etc/ld.so.preload".to_string()),
    ));
    0
}

/// `handle_option_w()`: the initial working directory.
pub fn handle_option_w(state: &mut ProotState, value: ::core::option::Option<&str>) -> Status {
    state.config.cwd = Some(value.unwrap_or("").to_string());
    0
}

/// `handle_option_k()`: only the last `-k` is enabled.
pub fn handle_option_k(state: &mut ProotState, value: ::core::option::Option<&str>) -> Status {
    let value = value.unwrap_or("");
    if state
        .config
        .extensions
        .iter()
        .any(|extension| matches!(extension, ExtensionRequest::Kompat(_)))
    {
        state.config.note(
            Severity::Warning,
            crate::Origin::User,
            "option -k was already specified",
        );
        state.config.note(
            Severity::Info,
            crate::Origin::User,
            "only the last -k option is enabled",
        );
        state
            .config
            .extensions
            .retain(|extension| !matches!(extension, ExtensionRequest::Kompat(_)));
        let index = state.extensions.len() - 1;
        state.extensions.remove(index);
    }
    state
        .config
        .extensions
        .push(ExtensionRequest::Kompat(value.to_string()));
    // initialize_extension(tracee, kompat_callback, value): a failure is
    // only a warning.
    if let Err(_status) = initialize(state, value) {
        state.config.note(
            Severity::Warning,
            crate::Origin::Internal,
            format!("option \"-k {value}\" discarded"),
        );
    }
    0
}

/// `initialize_extension(tracee, callback, value)`: add the extension and
/// send it INITIALIZATION; a negative status means it was removed again.
fn initialize(state: &mut ProotState, value: &str) -> Result<(), i32> {
    state.extensions.new_extension(extension_callback);
    let handle = state.extensions.intern_string(value);
    let status = state
        .extensions
        .notify_one(0, ExtensionEvent::Initialization, handle, 0);
    if status < 0 {
        state.extensions.remove(0);
        return Err(status);
    }
    Ok(())
}

/// `handle_option_i()`: only the last `-i/-0/-S` is enabled.
pub fn handle_option_i(state: &mut ProotState, value: ::core::option::Option<&str>) -> Status {
    let value = value.unwrap_or("");
    if state
        .config
        .extensions
        .iter()
        .any(|extension| matches!(extension, ExtensionRequest::FakeId0(_)))
    {
        state.config.note(
            Severity::Warning,
            crate::Origin::User,
            "option -i/-0/-S was already specified",
        );
        state.config.note(
            Severity::Info,
            crate::Origin::User,
            "only the last -i/-0/-S option is enabled",
        );
        state
            .config
            .extensions
            .retain(|extension| !matches!(extension, ExtensionRequest::FakeId0(_)));
        let index = state.extensions.len() - 1;
        state.extensions.remove(index);
    }
    state
        .config
        .extensions
        .push(ExtensionRequest::FakeId0(value.to_string()));
    let _ = initialize(state, value);
    0
}

/// `handle_option_0()`: `-i 0:0`.
#[allow(non_snake_case)] // the C name
pub fn handle_option_0(state: &mut ProotState, _value: ::core::option::Option<&str>) -> Status {
    handle_option_i(state, Some("0:0"))
}

/// `--kill-on-exit`.
pub fn handle_option_kill_on_exit(
    state: &mut ProotState,
    _value: ::core::option::Option<&str>,
) -> Status {
    state.config.kill_on_exit = true;
    0
}

/// `handle_option_v()`: the verboseness level, also kept in
/// `GLOBAL_VERBOSE_LEVEL`.
pub fn handle_option_v(state: &mut ProotState, value: ::core::option::Option<&str>) -> Status {
    let value = value.unwrap_or("");
    let Some(level) = parse_integer_option(&mut state.config, value, "-v") else {
        return -1;
    };
    state.config.verbose = level;
    crate::GLOBAL_VERBOSE_LEVEL.store(level, std::sync::atomic::Ordering::Relaxed);
    0
}

/// `handle_option_V()`: the version and the colophon, then stop (the C
/// returns -1 with `exit_failure` false).
#[allow(non_snake_case)] // the C name
pub fn handle_option_V(_state: &mut ProotState, _value: ::core::option::Option<&str>) -> Status {
    let cli = proot_cli();
    // The accelerators are build-time facts of the C; both are on here.
    let text = print_version(&cli, true, true);
    // The C printf()s the version (which ends its own line), the colophon and
    // the licenses.
    print!("{text}");
    println!("\n{}", cli.colophon);
    _state.config.exit_success = true;
    -1
}

/// `handle_option_h()`: the detailed usage, then stop.
#[allow(non_snake_case)] // the C name
pub fn handle_option_h(_state: &mut ProotState, _value: ::core::option::Option<&str>) -> Status {
    let cli = proot_cli();
    // The text ends its own lines, as the C printf()s do.
    print!("{}", crate::print_usage_with(&cli, &proot_options(), true));
    _state.config.exit_success = true;
    -1
}

/// `new_bindings()`: add each of `bindings`, expanding `$NAME` in front,
/// with `*path*` replaced by `value`.
pub fn new_bindings(state: &mut ProotState, bindings: &[&str], value: &str) {
    for binding in bindings {
        let path = if *binding != "*path*" {
            state.environment.expand(binding)
        } else {
            value.to_string()
        };
        let _ = new_binding(state, &path, None, false);
    }
}

/// `handle_option_R()`: `-r` plus the recommended bindings.
#[allow(non_snake_case)] // the C name
pub fn handle_option_R(state: &mut ProotState, value: ::core::option::Option<&str>) -> Status {
    let value = value.unwrap_or("");
    let status = handle_option_r(state, value.into());
    if status < 0 {
        return status;
    }
    new_bindings(state, RECOMMENDED_BINDINGS, value);
    0
}

/// `handle_option_S()`: `-0`, `-r` and the minimal bindings.
#[allow(non_snake_case)] // the C name
pub fn handle_option_S(state: &mut ProotState, value: ::core::option::Option<&str>) -> Status {
    let value = value.unwrap_or("");
    let status = handle_option_0(state, value.into());
    if status < 0 {
        return status;
    }
    let status = handle_option_r(state, value.into());
    if status < 0 {
        return status;
    }
    new_bindings(state, RECOMMENDED_SU_BINDINGS, value);
    0
}

/// `--link2symlink` / `-l`.
pub fn handle_option_link2symlink(
    state: &mut ProotState,
    _value: ::core::option::Option<&str>,
) -> Status {
    state.config.extensions.push(ExtensionRequest::Link2Symlink);
    let _ = initialize(state, "");
    0
}

/// The `--ashmem-memfd` option: only where the C defines `__ANDROID__ ||
/// __BIONIC__`.
pub const ASHMEM_OPTION: ProotOption = ProotOption {
    class: CLASS_EXTENSION,
    handler: handle_option_ashmem_memfd,
    description: "Emulate memfd_create support through ashmem and simulate fstat.st_size for ashmem",
    detail: "",
    arguments: ARGUMENTS_ASHMEM_MEMFD,
};

/// proot's option table, as the C builds it: [`PROOT_OPTIONS`], plus
/// [`ASHMEM_OPTION`] on Android (before `-H`, in the C's order).
pub fn proot_options() -> Vec<ProotOption> {
    #[cfg(not(target_os = "android"))]
    {
        PROOT_OPTIONS.to_vec()
    }
    #[cfg(target_os = "android")]
    {
        let mut options = PROOT_OPTIONS.to_vec();
        let at = options
            .iter()
            .position(|option| option.arguments[0].name == "-H")
            .unwrap_or(options.len());
        options.insert(at, ASHMEM_OPTION);
        options
    }
}

/// `--ashmem-memfd` (Android only in the C, accepted everywhere here).
pub fn handle_option_ashmem_memfd(
    state: &mut ProotState,
    _value: ::core::option::Option<&str>,
) -> Status {
    state.config.extensions.push(ExtensionRequest::AshmemMemfd);
    let _ = initialize(state, "");
    0
}

/// `--sysvipc`.
pub fn handle_option_sysvipc(
    state: &mut ProotState,
    _value: ::core::option::Option<&str>,
) -> Status {
    state.config.extensions.push(ExtensionRequest::Sysvipc);
    let _ = initialize(state, "");
    0
}

/// `-L`.
#[allow(non_snake_case)] // the C name
pub fn handle_option_L(state: &mut ProotState, _value: ::core::option::Option<&str>) -> Status {
    state
        .config
        .extensions
        .push(ExtensionRequest::FixSymlinkSize);
    let _ = initialize(state, "");
    0
}

/// `-H`.
#[allow(non_snake_case)] // the C name
pub fn handle_option_H(state: &mut ProotState, _value: ::core::option::Option<&str>) -> Status {
    state.config.extensions.push(ExtensionRequest::HiddenFiles);
    let _ = initialize(state, "");
    0
}

/// `-p`.
#[allow(non_snake_case)] // the C name
pub fn handle_option_p(state: &mut ProotState, _value: ::core::option::Option<&str>) -> Status {
    state.config.extensions.push(ExtensionRequest::PortSwitch);
    let _ = initialize(state, "");
    0
}

/// `pre_initialize_bindings()`: default the cwd to "." and the rootfs to
/// "/" when the options said nothing. Returns the cursor.
pub fn pre_initialize_bindings(state: &mut ProotState, _argv: &[String], cursor: usize) -> Status {
    if state.config.cwd.is_none() {
        let status = handle_option_w(state, Some("."));
        if status < 0 {
            return -1;
        }
    }
    if state.config.rootfs.is_none() {
        let status = handle_option_r(state, Some("/"));
        if status < 0 {
            return -1;
        }
    }
    cursor as Status
}

/// `post_initialize_exe()`: resolve the full host path of `qemu[0]`.
///
/// The C calls `which()`, a look-up in the guest namespace (through the
/// tracee's mappings); here the command is resolved against `host` with
/// `path-rs`'s `which()` in the nominal case, and a failure is the C's -1.
pub fn post_initialize_exe<H: Host>(
    state: &mut ProotState,
    host: &mut H,
    _argv: &[String],
    cursor: usize,
) -> Status {
    let _ = host; // The guest-namespace look-up belongs to the syscall stage.
    let Some(qemu) = state.config.qemu.clone() else {
        return cursor as Status;
    };
    let Some(first) = qemu.first() else {
        return cursor as Status;
    };
    let paths = state.environment.get("PATH");
    match path_rs::port::which(paths, first) {
        Ok(path) => {
            if let Some(qemu) = state.config.qemu.as_mut() {
                qemu[0] = path;
            }
            cursor as Status
        }
        Err(_) => -1,
    }
}

/// `initialize_cwd()`: canonicalize the working directory in the guest
/// rootfs, chop the finality, and keep `PWD` consistent.
///
/// The C canonicalizes through the tracee's bindings; here it goes through
/// `host` (`path-canon-rs`'s `canonicalize()`), with `getcwd()` as the base
/// when the cwd is relative.
pub fn initialize_cwd<H: Host>(state: &mut ProotState, host: &mut H) -> Status {
    let cwd = state.config.cwd.clone().unwrap_or_default();

    let base = if !cwd.starts_with('/') {
        match std::env::current_dir() {
            Ok(dir) => dir.to_string_lossy().into_owned(),
            Err(error) => {
                state.config.note(
                    Severity::Error,
                    crate::Origin::Internal,
                    format!(
                        "getcwd: {}",
                        error
                            .raw_os_error()
                            .map(strerror)
                            .unwrap_or("Unknown error")
                    ),
                );
                return -1;
            }
        }
    } else {
        "/".to_string()
    };

    // The ending "." ensures canonicalize() reports an error when the cwd
    // does not exist or is not a directory.
    let Ok(path2) = path_string_rs::join_paths(&[Some(&base), Some(&cwd), Some(".")]) else {
        state.config.note(
            Severity::Error,
            crate::Origin::Internal,
            "getcwd: File name too long",
        );
        return -1;
    };

    let mut path = "/".to_string();
    if path_canon_rs::canonicalize(host, &path2, true, &mut path, 0).is_err() {
        state.config.note(
            Severity::Warning,
            crate::Origin::User,
            format!("can't chdir(\"{path2}\") in the guest rootfs: No such file or directory"),
        );
        state.config.note(
            Severity::Info,
            crate::Origin::User,
            "default working directory is now \"/\"",
        );
        path = "/".to_string();
    }
    let path = path_string_rs::chop_finality(&path);

    state.config.cwd = Some(path.clone());
    // Keep this special environment variable consistent (setenv in the C).
    state.environment.vars.insert("PWD".to_string(), path);
    0
}

/// `initialize_exe()`: canonicalize the command from a guest point of view.
///
/// `exe` defaults to "/bin/sh"; the look-up is `which()` on `paths` (the
/// reconfigured PATH, or $PATH), then the result is the command that will be
/// executed.
pub fn initialize_exe(state: &mut ProotState, exe: ::core::option::Option<&str>) -> Status {
    let exe = exe.unwrap_or("/bin/sh");
    let paths = state.environment.get("PATH");
    match path_rs::port::which(paths, exe) {
        Ok(path) => {
            state.config.initial_exe = Some(path);
            0
        }
        Err(_) => {
            // The C's which() reports the look-up before returning NULL.
            note_exe_not_found(state, exe);
            -1
        }
    }
}

/// The note `initialize_exe()` prints when `which()` found nothing.
pub fn note_exe_not_found(state: &mut ProotState, exe: &str) {
    let rootfs = state
        .config
        .rootfs
        .clone()
        .unwrap_or_else(|| "/".to_string());
    let cwd = state.config.cwd.clone().unwrap_or_default();
    let paths = state.environment.get("PATH").unwrap_or("(null)");
    state.config.note(
        Severity::Error,
        crate::Origin::User,
        format!("'{exe}' not found (root = {rootfs}, cwd = {cwd}, $PATH={paths})"),
    );
}

/// `strerror()` for the few errors initialize_cwd() reports.
fn strerror(errno: i32) -> &'static str {
    match errno {
        2 => "No such file or directory",
        13 => "Permission denied",
        36 => "File name too long",
        _ => "Unknown error",
    }
}

/// The option aliases of one option, from the C's initializers.
const ARGUMENTS_R: &[Argument] = &[
    Argument::with_value("-r", ' ', "path"),
    Argument::with_value("--rootfs", '=', "path"),
    Argument::flag(""),
];
const ARGUMENTS_B: &[Argument] = &[
    Argument::with_value("-b", ' ', "path"),
    Argument::with_value("--bind", '=', "path"),
    Argument::with_value("-m", ' ', "path"),
    Argument::with_value("--mount", '=', "path"),
    Argument::flag(""),
];
const ARGUMENTS_Q: &[Argument] = &[
    Argument::with_value("-q", ' ', "command"),
    Argument::with_value("--qemu", '=', "command"),
    Argument::flag(""),
];
const ARGUMENTS_W: &[Argument] = &[
    Argument::with_value("-w", ' ', "path"),
    Argument::with_value("--pwd", '=', "path"),
    Argument::with_value("--cwd", '=', "path"),
    Argument::flag(""),
];
const ARGUMENTS_KILL_ON_EXIT: &[Argument] = &[Argument::flag("--kill-on-exit"), Argument::flag("")];
const ARGUMENTS_V: &[Argument] = &[
    Argument::with_value("-v", ' ', "value"),
    Argument::with_value("--verbose", '=', "value"),
    Argument::flag(""),
];
const ARGUMENTS_VERSION: &[Argument] = &[
    Argument::flag("-V"),
    Argument::flag("--version"),
    Argument::flag("--about"),
    Argument::flag(""),
];
const ARGUMENTS_HELP: &[Argument] = &[
    Argument::flag("-h"),
    Argument::flag("--help"),
    Argument::flag("--usage"),
    Argument::flag(""),
];
const ARGUMENTS_K: &[Argument] = &[
    Argument::with_value("-k", ' ', "string"),
    Argument::with_value("--kernel-release", '=', "string"),
    Argument::flag(""),
];
const ARGUMENTS_0: &[Argument] = &[
    Argument::flag("-0"),
    Argument::flag("--root-id"),
    Argument::flag(""),
];
const ARGUMENTS_I: &[Argument] = &[
    Argument::with_value("-i", ' ', "string"),
    Argument::with_value("--change-id", '=', "string"),
    Argument::flag(""),
];
const ARGUMENTS_LINK2SYMLINK: &[Argument] = &[
    Argument::flag("--link2symlink"),
    Argument::flag("-l"),
    Argument::flag(""),
];
const ARGUMENTS_SYSVIPC: &[Argument] = &[Argument::flag("--sysvipc"), Argument::flag("")];
const ARGUMENTS_ASHMEM_MEMFD: &[Argument] = &[Argument::flag("--ashmem-memfd"), Argument::flag("")];
const ARGUMENTS_H: &[Argument] = &[Argument::flag("-H"), Argument::flag("")];
const ARGUMENTS_P: &[Argument] = &[Argument::flag("-p"), Argument::flag("")];
const ARGUMENTS_L: &[Argument] = &[Argument::flag("-L"), Argument::flag("")];
const ARGUMENTS_R_ALIAS: &[Argument] =
    &[Argument::with_value("-R", ' ', "path"), Argument::flag("")];
const ARGUMENTS_S_ALIAS: &[Argument] =
    &[Argument::with_value("-S", ' ', "path"), Argument::flag("")];

/// The callback the extension events go through (the C has one per
/// extension, `kompat_callback`, `fake_id0_callback`, ...); an extension is
/// one entry of the [`Extensions`] list with this callback.
fn extension_callback(
    _extension: &mut extension_rs::Extension,
    event: ExtensionEvent,
    data1: i64,
    data2: i64,
) -> i32 {
    // The behavior of each extension lives in its own crate; this records
    // the event so the embedding program can dispatch it.
    let _ = (event, data1, data2);
    0
}

/// The class names of the C's option sections.
pub const CLASS_REGULAR: &str = "Regular options";
/// `Extension options`.
pub const CLASS_EXTENSION: &str = "Extension options";
/// `Alias options`.
pub const CLASS_ALIAS: &str = "Alias options";

/// The `Option` table of proot, from `proot.h` (the descriptions kept
/// short: the detailed usage text lives in the C's `detail` fields).
pub const PROOT_OPTIONS: &[ProotOption] = &[
    ProotOption {
        class: CLASS_REGULAR,
        handler: handle_option_r,
        description: "Use *path* as the new guest root file-system, default is /.",
        detail: "\tThe specified path typically contains a Linux distribution where\n\
                 \tall new programs will be confined.  The default rootfs is /\n\
                 \twhen none is specified, this makes sense when the bind mechanism\n\
                 \tis used to relocate host files and directories, see the -b\n\
                 \toption and the Examples section for details.\n\
                 \t\n\
                 \tIt is recommended to use the -R or -S options instead.",
        arguments: ARGUMENTS_R,
    },
    ProotOption {
        class: CLASS_REGULAR,
        handler: handle_option_b,
        description: "Make the content of *path* accessible in the guest rootfs.",
        detail: "\tThis option makes any file or directory of the host rootfs\n\
                 \taccessible in the confined environment just as if it were part of\n\
                 \tthe guest rootfs.  By default the host path is bound to the same\n\
                 \tpath in the guest rootfs but users can specify any other location\n\
                 \twith the syntax: -b *host_path*:*guest_location*.  If the\n\
                 \tguest location is a symbolic link, it is dereferenced to ensure\n\
                 \tthe new content is accessible through all the symbolic links that\n\
                 \tpoint to the overlaid content.  In most cases this default\n\
                 \tbehavior shouldn't be a problem, although it is possible to\n\
                 \texplicitly not dereference the guest location by appending it the\n\
                 \t! character: -b *host_path*:*guest_location!*.",
        arguments: ARGUMENTS_B,
    },
    ProotOption {
        class: CLASS_REGULAR,
        handler: handle_option_q,
        description: "Execute guest programs through QEMU as specified by *command*.",
        detail: "\tEach time a guest program is going to be executed, PRoot inserts\n\
                 \tthe QEMU user-mode command in front of the initial request.\n\
                 \tThat way, guest programs actually run on a virtual guest CPU\n\
                 \temulated by QEMU user-mode.  The native execution of host programs\n\
                 \tis still effective and the whole host rootfs is bound to\n\
                 \t/host-rootfs in the guest environment.",
        arguments: ARGUMENTS_Q,
    },
    ProotOption {
        class: CLASS_REGULAR,
        handler: handle_option_w,
        description: "Set the initial working directory to *path*.",
        detail: "\tSome programs expect to be launched from a given directory but do\n\
                 \tnot perform any chdir by themselves.  This option avoids the\n\
                 \tneed for running a shell and then entering the directory manually.",
        arguments: ARGUMENTS_W,
    },
    ProotOption {
        class: CLASS_REGULAR,
        handler: handle_option_kill_on_exit,
        description: "Kill all processes on command exit.",
        detail: "\tWhen the executed command leaves orphean or detached processes\n\
                 \taround, proot waits until all processes possibly terminate. This option forces\n\
                 \tthe immediate termination of all tracee processes when the main command exits.",
        arguments: ARGUMENTS_KILL_ON_EXIT,
    },
    ProotOption {
        class: CLASS_REGULAR,
        handler: handle_option_v,
        description: "Set the level of debug information to *value*.",
        detail: "\tThe higher the integer value is, the more detailed debug\n\
                 \tinformation is printed to the standard error stream.  A negative\n\
                 \tvalue makes PRoot quiet except on fatal errors.",
        arguments: ARGUMENTS_V,
    },
    ProotOption {
        class: CLASS_REGULAR,
        handler: handle_option_V,
        description: "Print version, copyright, license and contact, then exit.",
        detail: "",
        arguments: ARGUMENTS_VERSION,
    },
    ProotOption {
        class: CLASS_REGULAR,
        handler: handle_option_h,
        description: "Print the version and the command-line usage, then exit.",
        detail: "",
        arguments: ARGUMENTS_HELP,
    },
    ProotOption {
        class: CLASS_EXTENSION,
        handler: handle_option_k,
        description: "Make current kernel appear as kernel release *string*.",
        detail: "\tIf a program is run on a kernel older than the one expected by its\n\
                 \tGNU C library, the following error is reported: \"FATAL: kernel too\n\
                 \told\".  To be able to run such programs, PRoot can emulate some of\n\
                 \tthe features that are available in the kernel release specified by\n\
                 \t*string* but that are missing in the current kernel.",
        arguments: ARGUMENTS_K,
    },
    ProotOption {
        class: CLASS_EXTENSION,
        handler: handle_option_0,
        description: "Make current user appear as \"root\" and fake its privileges.",
        detail: "\tSome programs will refuse to work if they are not run with \"root\"\n\
                 \tprivileges, even if there is no technical reason for that.  This\n\
                 \tis typically the case with package managers.  This option allows\n\
                 \tusers to bypass this kind of limitation by faking the user/group\n\
                 \tidentity, and by faking the success of some operations like\n\
                 \tchanging the ownership of files, changing the root directory to\n\
                 \t/, ...  Note that this option is quite limited compared to\n\
                 \tfakeroot.",
        arguments: ARGUMENTS_0,
    },
    ProotOption {
        class: CLASS_EXTENSION,
        handler: handle_option_i,
        description: "Make current user and group appear as *string* \"uid:gid\".",
        detail: "\tThis option makes the current user and group appear as uid and\n\
                 \tgid.  Likewise, files actually owned by the current user and\n\
                 \tgroup appear as if they were owned by uid and gid instead.\n\
                 \tNote that the -0 option is the same as -i 0:0.",
        arguments: ARGUMENTS_I,
    },
    ProotOption {
        class: CLASS_EXTENSION,
        handler: handle_option_link2symlink,
        description: "Replace hard links with symlinks, pretending they are really hardlinks",
        detail: "\tEmulates hard links with symbolic links when SELinux policies\n\
                 \tdo not allow hard links.",
        arguments: ARGUMENTS_LINK2SYMLINK,
    },
    ProotOption {
        class: CLASS_EXTENSION,
        handler: handle_option_sysvipc,
        description: "Handle System V IPC syscalls in proot",
        detail: "\tHandles System V IPC syscalls (shmget, semget, msgget, etc.)\n\
                 \tsyscalls inside proot. IPC is handled inside proot and launching 2 proot instances\n\
                 \twill lead to 2 different IPC Namespaces",
        arguments: ARGUMENTS_SYSVIPC,
    },
    ProotOption {
        class: CLASS_EXTENSION,
        handler: handle_option_H,
        description: "Hide files and directories starting with '.proot.' .",
        detail: "",
        arguments: ARGUMENTS_H,
    },
    ProotOption {
        class: CLASS_EXTENSION,
        handler: handle_option_p,
        description: "Modify bindings to protected ports to use a higher port number.",
        detail: "",
        arguments: ARGUMENTS_P,
    },
    ProotOption {
        class: CLASS_EXTENSION,
        handler: handle_option_L,
        description: "Correct the size returned from lstat for symbolic links.",
        detail: "",
        arguments: ARGUMENTS_L,
    },
    ProotOption {
        class: CLASS_ALIAS,
        handler: handle_option_R,
        description: "Alias: -r *path* + a couple of recommended -b.",
        detail: "\tPrograms isolated in *path*, a guest rootfs, might still need to\n\
                 \taccess information about the host system, as it is illustrated in\n\
                 \tthe Examples section of the manual.  These host information\n\
                 \tare typically: user/group definition, network setup, run-time\n\
                 \tinformation, users' files, ...  On all Linux distributions, they\n\
                 \tall lie in a couple of host files and directories that are\n\
                 \tautomatically bound by this option:\n\
                 \t\n\
                 \t    * /etc/host.conf\n\
                 \t    * /etc/hosts\n\
                 \t    * /etc/hosts.equiv\n\
                 \t    * /etc/mtab\n\
                 \t    * /etc/netgroup\n\
                 \t    * /etc/networks\n\
                 \t    * /etc/passwd\n\
                 \t    * /etc/group\n\
                 \t    * /etc/nsswitch.conf\n\
                 \t    * /etc/resolv.conf\n\
                 \t    * /etc/localtime\n\
                 \t    * /dev/\n\
                 \t    * /sys/\n\
                 \t    * /proc/\n\
                 \t    * /tmp/\n\
                 \t    * /run/\n\
                 \t    * /var/run/dbus/system_bus_socket\n\
                 \t    * $HOME",
        arguments: ARGUMENTS_R_ALIAS,
    },
    ProotOption {
        class: CLASS_ALIAS,
        handler: handle_option_S,
        description: "Alias: -0 -r *path* + a couple of recommended -b.",
        detail: "\tThis option is useful to safely create and install packages into\n\
                 \tthe guest rootfs.  It is similar to the -R option expect it\n\
                 \tenables the -0 option and binds only the following minimal set\n\
                 \tof paths to avoid unexpected changes on host files:\n\
                 \t\n\
                 \t    * /etc/host.conf\n\
                 \t    * /etc/hosts\n\
                 \t    * /etc/nsswitch.conf\n\
                 \t    * /etc/resolv.conf\n\
                 \t    * /dev/\n\
                 \t    * /sys/\n\
                 \t    * /proc/\n\
                 \t    * /tmp/\n\
                 \t    * /run/shm\n\
                 \t    * $HOME",
        arguments: ARGUMENTS_S_ALIAS,
    },
];

/// The version of the vendored PRoot (`build.h`'s `VERSION`, from the fixed
/// `git describe` in CMakeLists.txt).
pub const PROOT_VERSION: &str = "v5.1.107.102-46-gc0b2d09";

/// The C's `proot_cli`, with the version of `build.h`.
pub fn proot_cli() -> Cli {
    Cli {
        name: "proot",
        version: PROOT_VERSION,
        subtitle: "chroot, mount --bind, and binfmt_misc without privilege/setup",
        synopsis: "proot [option] ... [command]",
        colophon: "Visit https://github.com/termux/proot/issues for help, bug reports, etc...\n\
Copyright (C) 2015 STMicroelectronics, licensed under GPL v2 or later.",
        logo: " _____ _____              ___\n\
|  __ \\  __ \\_____  _____|   |_\n\
|   __/     /  _  \\/  _  \\    _|\n\
|__|  |__|__\\_____/\\_____/\\____|",
        pre_initialize_bindings: None,
        post_initialize_bindings: None,
        pre_initialize_cwd: None,
        post_initialize_cwd: None,
        pre_initialize_exe: None,
        post_initialize_exe: None,
        options: &[],
    }
}

/// Runs `argv` through proot's option table: the C's `parse_config()`
/// loop, with the handlers of [`PROOT_OPTIONS`].
///
/// Returns the index of the command in `argv` (the C's return value), or
/// a negative status: -1 on error, -2 when -h/-V stopped it.
pub fn parse_argv(state: &mut ProotState, argv: &[String]) -> Status {
    if argv.len() == 1 {
        let cli = proot_cli();
        print!("{}", crate::print_usage_with(&cli, &proot_options(), false));
        return -1;
    }

    let options = proot_options();
    let mut pending: ::core::option::Option<ProotHandler> = None;
    let mut index = 1;
    while index < argv.len() {
        let arg = &argv[index];

        if let Some(handler) = pending {
            let status = handler(state, Some(arg));
            if status < 0 {
                return -2;
            }
            pending = None;
            index += 1;
            continue;
        }

        if !arg.starts_with('-') {
            break;
        }

        let mut matched: ::core::option::Option<(&ProotOption, &Argument, usize)> = None;
        'outer: for option in &options {
            for argument in option.arguments {
                if argument.name.is_empty() {
                    break;
                }
                let length = argument.name.len();
                if !arg.starts_with(argument.name) {
                    continue;
                }
                if arg.len() > length && arg.as_bytes()[length] as char != argument.separator {
                    state.config.note(
                        Severity::Error,
                        crate::Origin::User,
                        format!(
                            "option '{arg}' expects a value separated by '{}'.",
                            argument.separator
                        ),
                    );
                    return -1;
                }
                matched = Some((option, argument, length));
                break 'outer;
            }
        }

        let Some((option, argument, length)) = matched else {
            state.config.note(
                Severity::Error,
                crate::Origin::User,
                format!("unknown option '{arg}'."),
            );
            return -1;
        };

        if !argument.has_value() {
            let status = (option.handler)(state, None);
            if status < 0 {
                return -2;
            }
        } else if arg.as_bytes().get(length).map(|&byte| byte as char) == Some(argument.separator) {
            let status = (option.handler)(state, Some(&arg[length + 1..]));
            if status < 0 {
                return -2;
            }
        } else {
            if argument.separator != ' ' {
                state.config.note(
                    Severity::Error,
                    crate::Origin::User,
                    format!(
                        "option '{arg}' expects a value separated by '{}'.",
                        argument.separator
                    ),
                );
                return -1;
            }
            pending = Some(option.handler);
        }

        if pending.is_some() && index == argv.len() - 1 {
            state.config.note(
                Severity::Error,
                crate::Origin::User,
                format!("missing value for option '{arg}'."),
            );
            return -1;
        }
        index += 1;
    }

    // HOOK_CONFIG: pre_initialize_bindings, then the cwd and exe phases.
    let cursor = pre_initialize_bindings(state, argv, index);
    if cursor < 0 {
        return -1;
    }
    cursor
}

/// `get_proot_cli()`: the tool name, for the diagnostics.
pub fn tool_name() -> &'static str {
    "proot"
}

/// A file system for the tests: every path exists, except under `missing`.
#[cfg(test)]
#[derive(Default)]
struct FakeFs {
    missing: Vec<Vec<u8>>,
    resolved: Vec<(Vec<u8>, Vec<u8>)>,
    cwd: Vec<u8>,
}

#[cfg(test)]
impl ProotFs for FakeFs {
    fn realpath2(&mut self, path: &[u8], _deref_final: bool) -> Result<Vec<u8>, i32> {
        if self
            .missing
            .iter()
            .any(|missing| path.starts_with(missing.as_slice()))
        {
            Err(-2) // -ENOENT
        } else if let Some((_, resolved)) = self.resolved.iter().find(|(from, _)| from == path) {
            Ok(resolved.clone())
        } else {
            Ok(path.to_vec())
        }
    }

    fn getcwd2(&mut self) -> Result<Vec<u8>, i32> {
        Ok(self.cwd.clone())
    }
}

#[cfg(test)]
mod startup_tests {
    use super::*;

    #[derive(Default)]
    struct Hooks {
        pid: i32,
        created: Vec<i32>,
        pids: Vec<(i32, i32)>,
        verbose: Vec<(i32, i32)>,
        extensions: Vec<(i32, ExtensionKind, ::core::option::Option<String>)>,
        notes: Vec<(i32, String)>,
        launched: Vec<Vec<String>>,
        launch_status: i32,
        launch_is_child: bool,
        execve_help: Vec<(i32, i32)>,
        loop_status: i32,
        freed: Vec<i32>,
    }

    impl StartupHooks for Hooks {
        fn create_first_tracee(&mut self) -> i32 {
            self.created.push(0);
            0
        }
        fn set_tracee_pid(&mut self, tracee: i32, pid: i32) {
            self.pids.push((tracee, pid));
        }
        fn getpid(&self) -> i32 {
            self.pid
        }
        fn set_verbose(&mut self, tracee: i32, level: i32) {
            self.verbose.push((tracee, level));
        }
        fn initialize_extension(
            &mut self,
            tracee: i32,
            callback: ExtensionKind,
            cli: ::core::option::Option<&str>,
        ) -> i32 {
            self.extensions
                .push((tracee, callback, cli.map(str::to_string)));
            0
        }
        fn note(&mut self, tracee: i32, message: &str) {
            self.notes.push((tracee, message.to_string()));
        }
        fn launch_process(&mut self, _tracee: i32, argv: &[String]) -> (i32, bool) {
            self.launched.push(argv.to_vec());
            (self.launch_status, self.launch_is_child)
        }
        fn print_execve_help(&mut self, tracee: i32, status: i32) {
            self.execve_help.push((tracee, status));
        }
        fn event_loop(&mut self) -> i32 {
            self.loop_status
        }
        fn free_tracee(&mut self, tracee: i32) {
            self.freed.push(tracee);
        }
    }

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    fn state() -> ProotState {
        ProotState::new(
            "proot",
            Environment::from_vars(["HOME=/home/user"]),
            Box::new(FakeFs::default()),
        )
    }

    #[test]
    fn the_command_is_launched_and_the_event_loop_runs() {
        let mut state = state();
        let mut hooks = Hooks {
            pid: 1234,
            loop_status: 7,
            ..Hooks::default()
        };
        let outcome = startup(
            &mut state,
            &mut hooks,
            &argv(&["proot", "-v", "2", "-r", "/rootfs", "/bin/sh", "-c", "true"]),
            &Environment::from_vars(Vec::<String>::new()),
        );
        assert_eq!(outcome, StartupOutcome::Exit(7));
        assert_eq!(hooks.created, vec![0]);
        assert_eq!(hooks.pids, vec![(0, 1234)]);
        assert_eq!(hooks.extensions.len(), 1);
        assert_eq!(hooks.extensions[0].1, ExtensionKind::Mountinfo);
        assert_eq!(hooks.launched, vec![argv(&["/bin/sh", "-c", "true"])]);
        assert!(hooks.execve_help.is_empty());
        assert!(hooks.freed.is_empty());
    }

    #[test]
    fn the_environment_sets_the_verboseness_and_the_mountinfo_extension() {
        let mut state = state();
        let mut hooks = Hooks {
            pid: 1,
            ..Hooks::default()
        };
        let environment = Environment::from_vars(["PROOT_VERBOSE=3", "PROOT_NO_MOUNTINFO=1"]);
        let outcome = startup(
            &mut state,
            &mut hooks,
            &argv(&["proot", "/bin/sh"]),
            &environment,
        );
        assert_eq!(outcome, StartupOutcome::Exit(0));
        assert_eq!(hooks.verbose, vec![(0, 3)]);
        assert!(hooks.extensions.is_empty());
    }

    #[test]
    fn a_parse_error_frees_the_tracee() {
        let mut state = state();
        let mut hooks = Hooks {
            pid: 1,
            ..Hooks::default()
        };
        let outcome = startup(
            &mut state,
            &mut hooks,
            &argv(&["proot", "--not-an-option"]),
            &Environment::from_vars(Vec::<String>::new()),
        );
        assert_eq!(outcome, StartupOutcome::Error { exit_failure: true });
        assert_eq!(hooks.freed, vec![0]);
        assert!(hooks.launched.is_empty());
    }

    #[test]
    fn help_exits_successfully() {
        let mut state = state();
        let mut hooks = Hooks {
            pid: 1,
            ..Hooks::default()
        };
        let outcome = startup(
            &mut state,
            &mut hooks,
            &argv(&["proot", "-h"]),
            &Environment::from_vars(Vec::<String>::new()),
        );
        assert_eq!(
            outcome,
            StartupOutcome::Error {
                exit_failure: false
            }
        );
    }

    #[test]
    fn a_launch_error_in_the_child_is_fatal() {
        let mut state = state();
        let mut hooks = Hooks {
            pid: 1,
            launch_status: -2,
            launch_is_child: true,
            ..Hooks::default()
        };
        let outcome = startup(
            &mut state,
            &mut hooks,
            &argv(&["proot", "/bin/sh"]),
            &Environment::from_vars(Vec::<String>::new()),
        );
        assert_eq!(outcome, StartupOutcome::Error { exit_failure: true });
        assert_eq!(hooks.execve_help, vec![(0, -2)]);
        assert_eq!(hooks.freed, vec![0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_state() -> ProotState {
        ProotState::new(
            "proot",
            Environment::from_vars(["HOME=/home/user", "PATH=/bin:/usr/bin"]),
            Box::new(FakeFs::default()),
        )
    }

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn the_rootfs_is_a_binding_to_the_guest_root() {
        let mut state = new_state();
        handle_option_r(&mut state, Some("/data/data/com.termux/files"));
        assert_eq!(
            state.config.rootfs.as_deref(),
            Some("/data/data/com.termux/files")
        );
        assert_eq!(
            state.config.user_bindings,
            vec![(
                "/data/data/com.termux/files".to_string(),
                Some("/".to_string())
            )]
        );
    }

    #[test]
    fn a_missing_binding_is_warned_about() {
        let fs = FakeFs {
            missing: vec![b"/nonexistent".to_vec()],
            ..FakeFs::default()
        };
        let mut state = ProotState::new(
            "proot",
            Environment::from_vars(Vec::<String>::new()),
            Box::new(fs),
        );
        // The C's new_binding() fails, so the option does.
        assert_eq!(handle_option_r(&mut state, Some("/nonexistent")), -1);
        assert_eq!(state.config.notes.len(), 1);
        assert!(
            state.config.notes[0]
                .message
                .contains("can't sanitize binding \"/nonexistent\"")
        );
        assert!(state.config.user_bindings.is_empty());
        assert_eq!(state.config.rootfs, None);

        // PROOT_IGNORE_MISSING_BINDINGS silences the warning; it still fails.
        let fs = FakeFs {
            missing: vec![b"/nonexistent".to_vec()],
            ..FakeFs::default()
        };
        let mut state = ProotState::new(
            "proot",
            Environment::from_vars(["PROOT_IGNORE_MISSING_BINDINGS=1"]),
            Box::new(fs),
        );
        assert_eq!(handle_option_r(&mut state, Some("/nonexistent")), -1);
        assert!(state.config.notes.is_empty());

        // -b checks its host part too.
        let fs = FakeFs {
            missing: vec![b"/gone".to_vec()],
            ..FakeFs::default()
        };
        let mut state = ProotState::new("proot", Environment::default(), Box::new(fs));
        // The C warns but carries on: the status is ignored.
        assert_eq!(handle_option_b(&mut state, Some("/gone:/x")), 0);
        assert_eq!(state.config.notes.len(), 1);
    }

    #[test]
    fn a_binding_splits_on_the_colon() {
        let mut state = new_state();
        handle_option_b(&mut state, Some("/host"));
        handle_option_b(&mut state, Some("/a:/b"));
        assert_eq!(
            state.config.user_bindings,
            vec![
                ("/host".to_string(), Some("/host".to_string())),
                ("/a".to_string(), Some("/b".to_string()))
            ]
        );
    }

    /// -b /home (a symlink on the device) must store the canonical host
    /// path: get_binding() compares it against the paths the kernel reports,
    /// and a non-canonical host misses, so detranslate_path() falls through
    /// to strip_root() and fails with EPERM outside the rootfs (find(1):
    /// "Operation not permitted").
    #[test]
    fn a_binding_host_is_stored_canonicalized() {
        let fs = FakeFs {
            resolved: vec![(
                b"/home".to_vec(),
                b"/data/user/0/app/files/local/home".to_vec(),
            )],
            ..FakeFs::default()
        };
        let mut state = ProotState::new("proot", Environment::default(), Box::new(fs));
        handle_option_b(&mut state, Some("/home"));
        assert_eq!(
            state.config.user_bindings,
            vec![(
                "/data/user/0/app/files/local/home".to_string(),
                Some("/home".to_string())
            )]
        );
    }

    #[test]
    fn qemu_splits_on_spaces_and_adds_bindings() {
        let mut state = new_state();
        handle_option_q(&mut state, Some("qemu-arm -L  /usr/arm-linux "));
        assert_eq!(
            state.config.qemu,
            Some(vec![
                "qemu-arm".to_string(),
                "-L".to_string(),
                "/usr/arm-linux".to_string()
            ])
        );
        assert_eq!(
            state.config.user_bindings,
            vec![
                ("/".to_string(), Some(HOST_ROOTFS.to_string())),
                (
                    "/dev/null".to_string(),
                    Some("/etc/ld.so.preload".to_string())
                )
            ]
        );
    }

    #[test]
    fn only_the_last_kernel_release_is_kept() {
        let mut state = new_state();
        handle_option_k(&mut state, Some("2.6.0"));
        handle_option_k(&mut state, Some("4.19.0"));
        assert_eq!(
            state.config.extensions,
            vec![ExtensionRequest::Kompat("4.19.0".to_string())]
        );
        assert_eq!(state.config.notes.len(), 2);
        assert_eq!(
            state.config.notes[0].message,
            "option -k was already specified"
        );
    }

    #[test]
    fn only_the_last_id_is_kept() {
        let mut state = new_state();
        handle_option_0(&mut state, None);
        handle_option_i(&mut state, Some("1000:1000"));
        assert_eq!(
            state.config.extensions,
            vec![ExtensionRequest::FakeId0("1000:1000".to_string())]
        );
        assert_eq!(
            state.config.notes[0].message,
            "option -i/-0/-S was already specified"
        );
    }

    #[test]
    fn the_verbose_level_is_global() {
        let mut state = new_state();
        handle_option_v(&mut state, Some("3"));
        assert_eq!(state.config.verbose, 3);
        assert_eq!(
            crate::GLOBAL_VERBOSE_LEVEL.load(std::sync::atomic::Ordering::Relaxed),
            3
        );
        // Not an integer: an error note and a failure.
        assert_eq!(handle_option_v(&mut state, Some("abc")), -1);
        assert_eq!(
            state.config.last_note().unwrap().message,
            "option `-v` expects an integer value."
        );
    }

    #[test]
    fn the_aliases_bind_the_recommended_paths() {
        let mut state = new_state();
        handle_option_R(&mut state, Some("/guest"));
        // -r plus every recommended binding, $HOME expanded, *path* the value.
        let bindings = &state.config.user_bindings;
        assert_eq!(bindings[0], ("/guest".to_string(), Some("/".to_string())));
        assert_eq!(bindings.len(), 1 + RECOMMENDED_BINDINGS.len());
        assert!(bindings.contains(&("/etc/passwd".to_string(), Some("/etc/passwd".to_string()))));
        assert!(bindings.contains(&("/home/user".to_string(), Some("/home/user".to_string()))));
        assert!(bindings.contains(&("/guest".to_string(), Some("/guest".to_string()))));
    }

    #[test]
    fn the_su_alias_is_root() {
        let mut state = new_state();
        handle_option_S(&mut state, Some("/guest"));
        assert!(
            state
                .config
                .extensions
                .contains(&ExtensionRequest::FakeId0("0:0".to_string()))
        );
        assert_eq!(state.config.user_bindings[1].0, "/etc/host.conf");
    }

    #[test]
    fn the_bindings_default_to_dot_and_slash() {
        let mut state = new_state();
        let cursor = pre_initialize_bindings(&mut state, &[], 2);
        assert_eq!(cursor, 2);
        assert_eq!(state.config.cwd.as_deref(), Some("."));
        assert_eq!(state.config.rootfs.as_deref(), Some("/"));

        // Given values are kept.
        let mut state = new_state();
        state.config.cwd = Some("/work".to_string());
        state.config.rootfs = Some("/root".to_string());
        pre_initialize_bindings(&mut state, &[], 0);
        assert_eq!(state.config.cwd.as_deref(), Some("/work"));
        assert_eq!(state.config.rootfs.as_deref(), Some("/root"));
    }

    #[test]
    fn parse_argv_stops_at_the_command() {
        let mut state = new_state();
        let args = argv(&[
            "proot", "-r", "/guest", "-b", "/a:/b", "-0", "/bin/sh", "-c", "ls",
        ]);
        assert_eq!(parse_argv(&mut state, &args), 6);
        assert_eq!(state.config.rootfs.as_deref(), Some("/guest"));
        assert_eq!(
            state.config.user_bindings[1],
            ("/a".to_string(), Some("/b".to_string()))
        );

        // The defaults are applied by the hook.
        assert_eq!(state.config.cwd.as_deref(), Some("."));
    }

    #[test]
    fn parse_argv_reads_coalesced_values() {
        let mut state = new_state();
        let args = argv(&["proot", "--rootfs=/guest", "--verbose=5", "true"]);
        assert_eq!(parse_argv(&mut state, &args), 3);
        assert_eq!(state.config.rootfs.as_deref(), Some("/guest"));
        assert_eq!(state.config.verbose, 5);
    }

    #[test]
    fn parse_argv_reports_the_errors() {
        let mut state = new_state();
        assert_eq!(parse_argv(&mut state, &argv(&["proot", "--nope"])), -1);
        assert_eq!(
            state.config.last_note().unwrap().message,
            "unknown option '--nope'."
        );

        let mut state = new_state();
        assert_eq!(parse_argv(&mut state, &argv(&["proot", "-r"])), -1);
        assert_eq!(
            state.config.last_note().unwrap().message,
            "missing value for option '-r'."
        );

        let mut state = new_state();
        assert_eq!(parse_argv(&mut state, &argv(&["proot", "-r=/guest"])), -1);
        assert_eq!(
            state.config.last_note().unwrap().message,
            "option '-r=/guest' expects a value separated by ' '."
        );
    }

    #[test]
    fn parse_argv_handles_help_and_version() {
        let mut state = new_state();
        assert_eq!(parse_argv(&mut state, &argv(&["proot", "-h"])), -2);
        assert!(state.config.exit_success);
        let mut state = new_state();
        assert_eq!(parse_argv(&mut state, &argv(&["proot", "-V"])), -2);
        assert!(state.config.exit_success);
    }

    #[test]
    fn parse_argv_prints_the_usage_without_arguments() {
        let mut state = new_state();
        assert_eq!(parse_argv(&mut state, &argv(&["proot"])), -1);
    }

    #[test]
    fn initialize_cwd_canonicalizes_the_working_directory() {
        let mut host = path_canon_rs::RealFilesystemHost;
        let mut state = new_state();
        state.config.cwd = Some("/tmp/../usr".to_string());
        assert_eq!(initialize_cwd(&mut state, &mut host), 0);
        assert_eq!(state.config.cwd.as_deref(), Some("/usr"));
        // PWD follows the cwd.
        assert_eq!(state.environment.get("PWD"), Some("/usr"));

        // A missing directory: the warning and the fallback to "/".
        let mut state = new_state();
        state.config.cwd = Some("/definitely/not/here".to_string());
        assert_eq!(initialize_cwd(&mut state, &mut host), 0);
        assert_eq!(state.config.cwd.as_deref(), Some("/"));
        assert_eq!(state.config.notes[0].severity, Severity::Warning);
    }

    #[test]
    fn initialize_exe_finds_the_shell() {
        let mut state = new_state();
        state
            .environment
            .vars
            .insert("PATH".to_string(), "/bin:/usr/bin".to_string());
        assert_eq!(initialize_exe(&mut state, None), 0);
        let exe = state.config.initial_exe.unwrap();
        assert!(exe.ends_with("/bin/sh") || exe.starts_with("/usr/bin/sh") || exe.contains("sh"));

        let mut state = new_state();
        state
            .environment
            .vars
            .insert("PATH".to_string(), "/bin".to_string());
        assert_eq!(initialize_exe(&mut state, Some("/no/such/program")), -1);
    }

    #[test]
    fn post_initialize_exe_resolves_qemu() {
        let mut host = path_canon_rs::RealFilesystemHost;
        let mut state = new_state();
        state
            .environment
            .vars
            .insert("PATH".to_string(), "/bin:/usr/bin".to_string());
        state.config.qemu = Some(vec!["sh".to_string(), "-c".to_string()]);
        assert_eq!(post_initialize_exe(&mut state, &mut host, &[], 4), 4);
        let qemu = state.config.qemu.unwrap();
        assert!(qemu[0].starts_with('/'));

        // Nothing to do without qemu.
        let mut state = new_state();
        assert_eq!(post_initialize_exe(&mut state, &mut host, &[], 3), 3);
        assert!(state.config.qemu.is_none());
    }

    #[test]
    fn the_option_table_has_the_c_options() {
        let names: Vec<&str> = PROOT_OPTIONS
            .iter()
            .map(|option| option.arguments[0].name)
            .collect();
        for name in [
            "-r",
            "-b",
            "-q",
            "-w",
            "--kill-on-exit",
            "-v",
            "-V",
            "-h",
            "-k",
            "-0",
            "-i",
            "--link2symlink",
            "--sysvipc",
            "-H",
            "-p",
            "-L",
            "-R",
            "-S",
        ] {
            assert!(names.contains(&name), "{name} missing");
        }
        #[cfg(target_os = "android")]
        assert_eq!(PROOT_OPTIONS.len(), 19);
        #[cfg(not(target_os = "android"))]
        assert_eq!(PROOT_OPTIONS.len(), 18);
    }

    #[test]
    fn the_cli_is_the_c_one() {
        let cli = proot_cli();
        assert_eq!(cli.name, "proot");
        assert_eq!(cli.synopsis, "proot [option] ... [command]");
        assert!(cli.logo.contains("_____"));
    }
}

#[cfg(test)]
mod extension_tests {
    use super::*;

    fn new_state() -> ProotState {
        ProotState::new("proot", Environment::default(), Box::new(FakeFs::default()))
    }

    #[test]
    fn the_kernel_release_initializes_the_kompat_extension() {
        let mut state = new_state();
        handle_option_k(&mut state, Some("4.19.0"));
        assert_eq!(state.extensions.len(), 1);
        // The INITIALIZATION event carried the CLI argument.
        let log = state.extensions.log();
        assert_eq!(log[0].1, ExtensionEvent::Initialization);
        let handle = log[0].2;
        assert_eq!(state.extensions.string(handle), Some("4.19.0"));
        // The config chunk is the extension's own; it starts at 0 (none).
        assert!(state.extensions.entries[0].config.borrow().is_none());

        // A second -k removes the first extension first.
        handle_option_k(&mut state, Some("6.1.0"));
        assert_eq!(state.extensions.len(), 1);
        assert_eq!(
            state.extensions.log().last().unwrap().1,
            ExtensionEvent::Initialization
        );
        let removed = state
            .extensions
            .log()
            .iter()
            .any(|entry| entry.1 == ExtensionEvent::Removed);
        assert!(removed);
    }

    #[test]
    fn the_id_option_initializes_the_fake_id0_extension() {
        let mut state = new_state();
        handle_option_0(&mut state, None);
        assert_eq!(state.extensions.len(), 1);
        handle_option_i(&mut state, Some("1000:1000"));
        assert_eq!(state.extensions.len(), 1);
        assert_eq!(
            state
                .extensions
                .log()
                .iter()
                .filter(|entry| entry.1 == ExtensionEvent::Initialization)
                .count(),
            2
        );
    }

    #[test]
    fn the_su_alias_initializes_one_fake_id0() {
        let mut state = new_state();
        handle_option_S(&mut state, Some("/guest"));
        // -0 (then -r) inside -S: one fake_id0, no duplicate warning.
        assert_eq!(state.extensions.len(), 1);
        assert!(
            !state
                .config
                .notes
                .iter()
                .any(|note| note.message.contains("already specified"))
        );
    }

    #[test]
    fn the_plain_extension_flags_are_initialized() {
        let mut state = new_state();
        handle_option_H(&mut state, None);
        handle_option_p(&mut state, None);
        handle_option_L(&mut state, None);
        handle_option_sysvipc(&mut state, None);
        handle_option_ashmem_memfd(&mut state, None);
        handle_option_link2symlink(&mut state, None);
        assert_eq!(state.extensions.len(), 6);
        assert_eq!(
            state
                .extensions
                .log()
                .iter()
                .filter(|entry| entry.1 == ExtensionEvent::Initialization)
                .count(),
            6
        );
    }
}

/// The environment variable that sets the verboseness before the options.
pub const VERBOSE_ENV: &str = "PROOT_VERBOSE";
/// The environment variable that disables the mountinfo extension.
pub const NO_MOUNTINFO_ENV: &str = "PROOT_NO_MOUNTINFO";

/// What the startup sequence of `main()` needs from the rest of PRoot: the
/// registry of tracees, the extensions, the process.
pub trait StartupHooks {
    /// `get_tracee(NULL, 0, true)`: the first tracee, always there.
    fn create_first_tracee(&mut self) -> i32;
    /// `tracee->pid = getpid()`.
    fn set_tracee_pid(&mut self, tracee: i32, pid: i32);
    /// `getpid()`.
    fn getpid(&self) -> i32;
    /// `tracee->verbose = level; global_verbose_level = level`.
    fn set_verbose(&mut self, tracee: i32, level: i32);
    /// `initialize_extension(tracee, callback, cli)`: 0 or -1.
    fn initialize_extension(
        &mut self,
        tracee: i32,
        callback: ExtensionKind,
        cli: ::core::option::Option<&str>,
    ) -> i32;
    /// `note(tracee, WARNING, INTERNAL, message)`.
    fn note(&mut self, tracee: i32, message: &str);
    /// `initialize_bindings(tracee)`: install the guest name space (rootfs,
    /// bindings, working directory) from the configuration. Runs after
    /// `pre_initialize_bindings`, before the cwd is canonicalized. 0 or -1.
    fn initialize_bindings(&mut self, _tracee: i32, _state: &mut ProotState) -> i32 {
        0
    }
    /// `initialize_cwd(tracee)`: canonicalize the working directory in the
    /// guest name space the bindings describe. 0 or -1.
    fn initialize_cwd(&mut self, _tracee: i32, state: &mut ProotState) -> i32 {
        let mut host = path_canon_rs::RealFilesystemHost;
        initialize_cwd(state, &mut host) as i32
    }
    /// `initialize_exe(tracee)`: canonicalize the command in the guest name
    /// space. 0 or -1.
    fn initialize_exe(
        &mut self,
        _tracee: i32,
        state: &mut ProotState,
        exe: ::core::option::Option<&str>,
    ) -> i32 {
        initialize_exe(state, exe) as i32
    }
    /// `launch_process(tracee, argv)`: -errno on error, 0 otherwise, and
    /// whether this is the child that couldn't execute the program (the
    /// C compares `getpid()` with the pid it knew before the fork).
    fn launch_process(&mut self, tracee: i32, argv: &[String]) -> (i32, bool);
    /// `print_execve_help(tracee, tracee->exe, status)`.
    fn print_execve_help(&mut self, tracee: i32, status: i32);
    /// `event_loop()`: the exit status.
    fn event_loop(&mut self) -> i32;
    /// `TALLOC_FREE(tracee)`: the registry forgets it.
    fn free_tracee(&mut self, tracee: i32);
}

/// The extensions `main()` may initialize.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExtensionKind {
    /// `mountinfo_callback`.
    Mountinfo,
    /// `fake_id0_callback`.
    FakeId0,
    /// `hidden_files_callback`.
    HiddenFiles,
    /// `fix_symlink_size_callback`.
    FixSymlinkSize,
    /// `port_switch_callback`.
    PortSwitch,
    /// `kompat_callback`.
    Kompat,
    /// `ashmem_memfd_callback`.
    AshmemMemfd,
    /// `sysvipc_callback`.
    Sysvipc,
    /// `link2symlink_callback`.
    Link2Symlink,
}

/// The extension to initialize for an option's request, and its CLI
/// argument, when the runtime implements it.
pub fn extension_request_kind(
    request: &ExtensionRequest,
) -> ::core::option::Option<(ExtensionKind, ::core::option::Option<&str>)> {
    match request {
        ExtensionRequest::FakeId0(cli) => ::core::option::Option::Some((
            ExtensionKind::FakeId0,
            ::core::option::Option::Some(cli.as_str()),
        )),
        ExtensionRequest::HiddenFiles => {
            ::core::option::Option::Some((ExtensionKind::HiddenFiles, ::core::option::Option::None))
        }
        ExtensionRequest::FixSymlinkSize => ::core::option::Option::Some((
            ExtensionKind::FixSymlinkSize,
            ::core::option::Option::None,
        )),
        ExtensionRequest::PortSwitch => {
            ::core::option::Option::Some((ExtensionKind::PortSwitch, ::core::option::Option::None))
        }
        ExtensionRequest::Kompat(cli) => ::core::option::Option::Some((
            ExtensionKind::Kompat,
            ::core::option::Option::Some(cli.as_str()),
        )),
        ExtensionRequest::AshmemMemfd => {
            ::core::option::Option::Some((ExtensionKind::AshmemMemfd, ::core::option::Option::None))
        }
        ExtensionRequest::Sysvipc => {
            ::core::option::Option::Some((ExtensionKind::Sysvipc, ::core::option::Option::None))
        }
        ExtensionRequest::Link2Symlink => ::core::option::Option::Some((
            ExtensionKind::Link2Symlink,
            ::core::option::Option::None,
        )),
    }
}

/// `EXIT_FAILURE`.
pub const EXIT_FAILURE: i32 = 1;
/// `EXIT_SUCCESS`.
pub const EXIT_SUCCESS: i32 = 0;

/// What `main()` ends with.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum StartupOutcome {
    /// `exit(event_loop())`.
    Exit(i32),
    /// `goto error`, then `exit(exit_failure ? EXIT_FAILURE : EXIT_SUCCESS)`.
    Error {
        /// The `exit_failure` flag: false when -h or -V was handled.
        exit_failure: bool,
    },
    /// The command line asks for something this runtime does not implement
    /// yet (an extension the C initializes inside its option handler): the
    /// caller hands the whole command line to the original instead.
    Decline,
}

/// Port of the body of `main()` (`cli/cli.c:444`), once the command line is
/// in `argv` (with the program name at index 0) and the first tracee
/// exists.  `environment` is the process environment.
///
/// `--shm-helper` is handled by the caller: it runs another program.
pub fn startup(
    state: &mut ProotState,
    hooks: &mut dyn StartupHooks,
    argv: &[String],
    environment: &Environment,
) -> StartupOutcome {
    // Pre-create the first tracee (pid == 0).
    let tracee = hooks.create_first_tracee();
    hooks.set_tracee_pid(tracee, hooks.getpid());

    // Set verboseness from env variable, may be overridden by option.
    if let Some(verbose_env) = environment.get(VERBOSE_ENV)
        && let Ok(level) = verbose_env.trim().parse::<i32>()
    {
        hooks.set_verbose(tracee, level);
    }

    // Pre-configure the first tracee.
    let status = parse_argv(state, argv);
    if status < 0 {
        hooks.free_tracee(tracee);
        return StartupOutcome::Error {
            exit_failure: !state.config.exit_success,
        };
    }

    // An extension this runtime does not implement (link2symlink, sysvipc,
    // hidden files, ...) is initialized inside its C option handler: hand
    // the whole command line to the C rather than run it without the
    // extension. Checked before the bindings, which may touch the disk.
    if state
        .config
        .extensions
        .iter()
        .any(|request| extension_request_kind(request).is_none())
    {
        hooks.free_tracee(tracee);
        return StartupOutcome::Decline;
    }

    // parse_config's tail after the option loop: the bindings, cwd and exe
    // phases, in the C's order (the cwd is canonicalized through the guest
    // name space the bindings describe).
    let bindings_status = hooks.initialize_bindings(tracee, state);
    if bindings_status < 0
        || hooks.initialize_cwd(tracee, state) < 0
        || hooks.initialize_exe(tracee, state, argv.get(status as usize).map(String::as_str)) < 0
    {
        hooks.free_tracee(tracee);
        return StartupOutcome::Error {
            exit_failure: !state.config.exit_success,
        };
    }

    // The extensions the options asked for, in the order they were given
    // (the C initializes each one inside its option handler). The runtime
    // implements only some of them; the others keep their placeholder.
    for request in &state.config.extensions {
        if let Some((kind, cli)) = extension_request_kind(request) {
            hooks.initialize_extension(tracee, kind, cli);
        }
    }

    if environment.get(NO_MOUNTINFO_ENV).is_none() {
        let status = hooks.initialize_extension(
            tracee,
            ExtensionKind::Mountinfo,
            ::core::option::Option::None,
        );
        if status < 0 {
            hooks.note(tracee, "can't create a new extension");
        }
    }

    // Start the first tracee.
    let (status, is_child) = hooks.launch_process(tracee, &argv[status as usize..]);
    if status < 0 {
        hooks.print_execve_help(tracee, status);

        // This is the child of launch_process() if it couldn't execute
        // the program: the parent removes what it created.
        if is_child {
            hooks.free_tracee(tracee);
            return StartupOutcome::Error { exit_failure: true };
        }
        hooks.free_tracee(tracee);
        return StartupOutcome::Error {
            exit_failure: !state.config.exit_success,
        };
    }

    // Start tracing the first tracee and all its children.
    StartupOutcome::Exit(hooks.event_loop())
}
