// Port of `cli/proot.c` and `cli/proot.h`: the PRoot option table.
//
// shortcut: the long `--help` detail paragraphs are trimmed to their first
// line; the option names, classes, separators, handlers and descriptions are
// exact.  Upgrade if the man-page text in `-h` matters.

use std::os::raw::{c_char, c_int};

use crate::cli::{
    expand_front_variable, parse_integer_option, Argument, Cli, Handler, OptionDef,
    EXIT_FAILURE_ON_ERROR,
};
use crate::extension::{self, Callback};
use crate::note::{self, Origin, INFO, WARNING};
use crate::path::binding::{get_root, new_binding};
use crate::tracee::Tracee;

pub static RECOMMENDED_BINDINGS: &[&str] = &[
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

pub static RECOMMENDED_SU_BINDINGS: &[&str] = &[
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

/// `new_bindings()`: bind each entry, expanding `*path*` to `value`.
fn new_bindings(tracee: &mut Tracee, list: &[&str], value: &[u8]) {
    for entry in list {
        let path = if *entry != "*path*" {
            expand_front_variable(entry.as_bytes())
        } else {
            value.to_vec()
        };
        new_binding(tracee, &path, None, false);
    }
}

fn handle_option_r(tracee: &mut Tracee, _cli: &'static Cli, value: Option<&[u8]>) -> c_int {
    if new_binding(tracee, value.unwrap_or(b""), Some(b"/"), true).is_null() {
        return -1;
    }
    0
}

fn handle_option_b(tracee: &mut Tracee, _cli: &'static Cli, value: Option<&[u8]>) -> c_int {
    let value = value.unwrap_or(b"");
    let (host, guest) = match value.iter().position(|&c| c == b':') {
        Some(index) => (&value[..index], Some(&value[index + 1..])),
        None => (value, None),
    };
    new_binding(tracee, host, guest, true);
    0
}

fn handle_option_q(tracee: &mut Tracee, _cli: &'static Cli, value: Option<&[u8]>) -> c_int {
    let value = value.unwrap_or(b"");

    // Split on single spaces, like the C loop does.
    let fields: Vec<&[u8]> = value
        .split(|&c| c == b' ')
        .filter(|field| !field.is_empty())
        .collect();

    let array = crate::talloc::talloc_zero_size(
        tracee.ctx,
        (fields.len() + 1) * std::mem::size_of::<*mut c_char>(),
    ) as *mut *mut c_char;
    if array.is_null() {
        return -1;
    }
    for (index, field) in fields.iter().enumerate() {
        let text = crate::talloc::talloc_strndup(array as crate::talloc::Ctx, field.as_ptr() as *const c_char, field.len());
        if text.is_null() {
            return -1;
        }
        unsafe { *array.add(index) = text };
    }
    tracee.qemu = array;

    new_binding(tracee, b"/", Some(b"/host-rootfs"), true);
    new_binding(tracee, b"/dev/null", Some(b"/etc/ld.so.preload"), false);
    0
}

fn handle_option_w(tracee: &mut Tracee, _cli: &'static Cli, value: Option<&[u8]>) -> c_int {
    crate::path::tracee_fs_mut(tracee).cwd = value.unwrap_or(b"").to_vec();
    0
}

fn handle_option_k(tracee: &mut Tracee, _cli: &'static Cli, value: Option<&[u8]>) -> c_int {
    if !extension::get_extension(tracee, Callback::Kompat).is_null() {
        note::note(Some(tracee), WARNING, Origin::User, "option -k was already specified");
        note::note(
            Some(tracee),
            INFO,
            Origin::User,
            "only the last -k option is enabled",
        );
    }

    if extension::initialize_extension(tracee, Callback::Kompat, value) < 0 {
        note::note(
            Some(tracee),
            WARNING,
            Origin::Internal,
            &format!("option \"-k {}\" discarded", String::from_utf8_lossy(value.unwrap_or(b""))),
        );
    }
    0
}

fn handle_option_i(tracee: &mut Tracee, _cli: &'static Cli, value: Option<&[u8]>) -> c_int {
    if !extension::get_extension(tracee, Callback::FakeId0).is_null() {
        note::note(
            Some(tracee),
            WARNING,
            Origin::User,
            "option -i/-0/-S was already specified",
        );
        note::note(
            Some(tracee),
            INFO,
            Origin::User,
            "only the last -i/-0/-S option is enabled",
        );
    }

    let _ = extension::initialize_extension(tracee, Callback::FakeId0, value);
    0
}

fn handle_option_0(tracee: &mut Tracee, cli: &'static Cli, _value: Option<&[u8]>) -> c_int {
    handle_option_i(tracee, cli, Some(b"0:0"))
}

fn handle_option_kill_on_exit(
    tracee: &mut Tracee,
    _cli: &'static Cli,
    _value: Option<&[u8]>,
) -> c_int {
    tracee.killall_on_exit = true;
    0
}

fn handle_option_v(tracee: &mut Tracee, _cli: &'static Cli, value: Option<&[u8]>) -> c_int {
    let mut verbose = 0;
    if parse_integer_option(tracee, &mut verbose, value.unwrap_or(b""), "-v") < 0 {
        return -1;
    }
    tracee.verbose = verbose;
    unsafe { crate::note::GLOBAL_VERBOSE_LEVEL = verbose };
    0
}

fn handle_option_version(tracee: &mut Tracee, cli: &'static Cli, _value: Option<&[u8]>) -> c_int {
    let _ = tracee;
    crate::cli::print_version_for_main(cli);
    println!("\n{}", cli.colophon);
    unsafe { EXIT_FAILURE_ON_ERROR = false };
    -1
}

fn handle_option_h(tracee: &mut Tracee, cli: &'static Cli, _value: Option<&[u8]>) -> c_int {
    crate::cli::print_usage_for_main(tracee, cli, true);
    unsafe { EXIT_FAILURE_ON_ERROR = false };
    -1
}

fn handle_option_recommended(tracee: &mut Tracee, cli: &'static Cli, value: Option<&[u8]>) -> c_int {
    if handle_option_r(tracee, cli, value) < 0 {
        return -1;
    }
    new_bindings(tracee, RECOMMENDED_BINDINGS, value.unwrap_or(b""));
    0
}

fn handle_option_recommended_su(tracee: &mut Tracee, cli: &'static Cli, value: Option<&[u8]>) -> c_int {
    if handle_option_0(tracee, cli, value) < 0 {
        return -1;
    }
    if handle_option_r(tracee, cli, value) < 0 {
        return -1;
    }
    new_bindings(tracee, RECOMMENDED_SU_BINDINGS, value.unwrap_or(b""));
    0
}

fn handle_option_link2symlink(
    tracee: &mut Tracee,
    _cli: &'static Cli,
    _value: Option<&[u8]>,
) -> c_int {
    if extension::initialize_extension(tracee, Callback::Link2Symlink, None) < 0 {
        note::note(
            Some(tracee),
            WARNING,
            Origin::Internal,
            "link2symlink not initialized",
        );
    }
    0
}

fn handle_option_ashmem_memfd(
    tracee: &mut Tracee,
    _cli: &'static Cli,
    _value: Option<&[u8]>,
) -> c_int {
    if extension::initialize_extension(tracee, Callback::AshmemMemfd, None) < 0 {
        note::note(
            Some(tracee),
            WARNING,
            Origin::Internal,
            "ashmem-memfd not initialized",
        );
    }
    0
}

fn handle_option_sysvipc(tracee: &mut Tracee, _cli: &'static Cli, _value: Option<&[u8]>) -> c_int {
    if extension::initialize_extension(tracee, Callback::Sysvipc, None) < 0 {
        note::note(
            Some(tracee),
            WARNING,
            Origin::Internal,
            "sysvipc not initialized",
        );
    }
    0
}

fn handle_option_fix_symlink_size(tracee: &mut Tracee, _cli: &'static Cli, _value: Option<&[u8]>) -> c_int {
    let _ = extension::initialize_extension(tracee, Callback::FixSymlinkSize, None);
    0
}

fn handle_option_hidden_files(tracee: &mut Tracee, _cli: &'static Cli, _value: Option<&[u8]>) -> c_int {
    let _ = extension::initialize_extension(tracee, Callback::HiddenFiles, None);
    0
}

fn handle_option_p(tracee: &mut Tracee, _cli: &'static Cli, _value: Option<&[u8]>) -> c_int {
    let _ = extension::initialize_extension(tracee, Callback::PortSwitch, None);
    0
}

/// `post_initialize_exe()`: resolve the full path of `tracee.qemu[0]`.
fn post_initialize_exe(
    tracee: &mut Tracee,
    _cli: &'static Cli,
    _argc: &[Vec<u8>],
    cursor: usize,
) -> c_int {
    if tracee.qemu.is_null() {
        return cursor as c_int;
    }

    let qemu0 = unsafe {
        let first = *tracee.qemu;
        if first.is_null() {
            return cursor as c_int;
        }
        std::ffi::CStr::from_ptr(first).to_bytes().to_vec()
    };

    let paths = tracee.reconf.paths.clone();
    let path_list: Option<Vec<&[u8]>> = paths
        .as_ref()
        .map(|list| list.iter().map(|path| path.as_slice()).collect());

    match crate::path::which(Some(tracee), path_list.as_deref(), &qemu0) {
        Ok(path) => {
            let allocated =
                crate::talloc::talloc_strndup(tracee.qemu as crate::talloc::Ctx, path.as_ptr() as *const c_char, path.len());
            if allocated.is_null() {
                return -1;
            }
            unsafe { *tracee.qemu = allocated };
            cursor as c_int
        }
        Err(_) => -1,
    }
}

/// `pre_initialize_bindings()`: default the cwd and rootfs.
fn pre_initialize_bindings(
    tracee: &mut Tracee,
    cli: &'static Cli,
    _argc: &[Vec<u8>],
    cursor: usize,
) -> c_int {
    if crate::path::tracee_fs(tracee).cwd.is_empty() && handle_option_w(tracee, cli, Some(b".")) < 0 {
        return -1;
    }

    if get_root(tracee).is_empty() && handle_option_r(tracee, cli, Some(b"/")) < 0 {
        return -1;
    }

    cursor as c_int
}

macro_rules! arg {
    ($name:expr, $sep:expr, $value:expr) => {
        Argument {
            name: Some($name),
            separator: $sep,
            value: $value,
        }
    };
}

static OPTIONS: &[OptionDef] = &[
    OptionDef {
        class: "Regular options",
        arguments: &[
            arg!("-r", b' ', Some("path")),
            arg!("--rootfs", b'=', Some("path")),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_r as Handler),
        description: "Use *path* as the new guest root file-system, default is /.",
        detail: "\tThe specified path typically contains a Linux distribution where\n\tall new programs will be confined.",
    },
    OptionDef {
        class: "Regular options",
        arguments: &[
            arg!("-b", b' ', Some("path")),
            arg!("--bind", b'=', Some("path")),
            arg!("-m", b' ', Some("path")),
            arg!("--mount", b'=', Some("path")),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_b as Handler),
        description: "Make the content of *path* accessible in the guest rootfs.",
        detail: "\tThis option makes any file or directory of the host rootfs\n\taccessible in the confined environment.",
    },
    OptionDef {
        class: "Regular options",
        arguments: &[
            arg!("-q", b' ', Some("command")),
            arg!("--qemu", b'=', Some("command")),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_q as Handler),
        description: "Execute guest programs through QEMU as specified by *command*.",
        detail: "\tEach time a guest program is going to be executed, PRoot inserts\n\tthe QEMU user-mode command in front of the initial request.",
    },
    OptionDef {
        class: "Regular options",
        arguments: &[
            arg!("-w", b' ', Some("path")),
            arg!("--pwd", b'=', Some("path")),
            arg!("--cwd", b'=', Some("path")),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_w as Handler),
        description: "Set the initial working directory to *path*.",
        detail: "\tSome programs expect to be launched from a given directory but do\n\tnot perform any chdir by themselves.",
    },
    OptionDef {
        class: "Regular options",
        arguments: &[
            arg!("--kill-on-exit", 0, None),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_kill_on_exit as Handler),
        description: "Kill all processes on command exit.",
        detail: "\tWhen the executed command leaves orphean or detached processes\n\taround, proot waits until all processes possibly terminate.",
    },
    OptionDef {
        class: "Regular options",
        arguments: &[
            arg!("-v", b' ', Some("value")),
            arg!("--verbose", b'=', Some("value")),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_v as Handler),
        description: "Set the level of debug information to *value*.",
        detail: "\tThe higher the integer value is, the more detailed debug\n\tinformation is printed to the standard error stream.",
    },
    OptionDef {
        class: "Regular options",
        arguments: &[
            arg!("-V", 0, None),
            arg!("--version", 0, None),
            arg!("--about", 0, None),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_version as Handler),
        description: "Print version, copyright, license and contact, then exit.",
        detail: "",
    },
    OptionDef {
        class: "Regular options",
        arguments: &[
            arg!("-h", 0, None),
            arg!("--help", 0, None),
            arg!("--usage", 0, None),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_h as Handler),
        description: "Print the version and the command-line usage, then exit.",
        detail: "",
    },
    OptionDef {
        class: "Extension options",
        arguments: &[
            arg!("-k", b' ', Some("string")),
            arg!("--kernel-release", b'=', Some("string")),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_k as Handler),
        description: "Make current kernel appear as kernel release *string*.",
        detail: "\tIf a program is run on a kernel older than the one expected by its\n\tGNU C library, the following error is reported: \"FATAL: kernel too\n\told\".",
    },
    OptionDef {
        class: "Extension options",
        arguments: &[
            arg!("-0", 0, None),
            arg!("--root-id", 0, None),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_0 as Handler),
        description: "Make current user appear as \"root\" and fake its privileges.",
        detail: "\tSome programs will refuse to work if they are not run with \"root\"\n\tprivileges, even if there is no technical reason for that.",
    },
    OptionDef {
        class: "Extension options",
        arguments: &[
            arg!("-i", b' ', Some("string")),
            arg!("--change-id", b'=', Some("string")),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_i as Handler),
        description: "Make current user and group appear as *string* \"uid:gid\".",
        detail: "\tThis option makes the current user and group appear as uid and\n\tgid.",
    },
    OptionDef {
        class: "Extension options",
        arguments: &[
            arg!("--link2symlink", 0, None),
            arg!("-l", 0, None),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_link2symlink as Handler),
        description: "Replace hard links with symlinks, pretending they are really hardlinks",
        detail: "\tEmulates hard links with symbolic links when SELinux policies\n\tdo not allow hard links.",
    },
    OptionDef {
        class: "Extension options",
        arguments: &[
            arg!("--sysvipc", 0, None),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_sysvipc as Handler),
        description: "Handle System V IPC syscalls in proot",
        detail: "\tHandles System V IPC syscalls (shmget, semget, msgget, etc.)\n\tsyscalls inside proot.",
    },
    OptionDef {
        class: "Extension options",
        arguments: &[
            arg!("--ashmem-memfd", 0, None),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_ashmem_memfd as Handler),
        description: "Emulate memfd_create support through ashmem and simulate fstat.st_size for ashmem",
        detail: "",
    },
    OptionDef {
        class: "Extension options",
        arguments: &[
            arg!("-H", 0, None),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_hidden_files as Handler),
        description: "Hide files and directories starting with '.proot.' .",
        detail: "",
    },
    OptionDef {
        class: "Extension options",
        arguments: &[
            arg!("-p", 0, None),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_p as Handler),
        description: "Modify bindings to protected ports to use a higher port number.",
        detail: "",
    },
    OptionDef {
        class: "Extension options",
        arguments: &[
            arg!("-L", 0, None),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_fix_symlink_size as Handler),
        description: "Correct the size returned from lstat for symbolic links.",
        detail: "",
    },
    OptionDef {
        class: "Alias options",
        arguments: &[
            arg!("-R", b' ', Some("path")),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_recommended as Handler),
        description: "Alias: -r *path* + a couple of recommended -b.",
        detail: "\tPrograms isolated in *path*, a guest rootfs, might still need to\n\taccess information about the host system.",
    },
    OptionDef {
        class: "Alias options",
        arguments: &[
            arg!("-S", b' ', Some("path")),
            Argument { name: None, separator: 0, value: None },
        ],
        handler: Some(handle_option_recommended_su as Handler),
        description: "Alias: -0 -r *path* + a couple of recommended -b.",
        detail: "\tThis option is useful to safely create and install packages into\n\tthe guest rootfs.",
    },
];

pub static PROOT_CLI: Cli = Cli {
    version: "5.1.0",
    name: "proot",
    subtitle: "chroot, mount --bind, and binfmt_misc without privilege/setup",
    synopsis: "proot [option] ... [command]",
    colophon: "Visit https://github.com/termux/proot/issues for help, bug reports, etc...\nCopyright (C) 2015 STMicroelectronics, licensed under GPL v2 or later.",
    logo: " _____ _____              ___\n|  __ \\  __ \\_____  _____|   |_\n|   __/     /  _  \\/  _  \\    _|\n|__|  |__|__\\_____/\\_____/\\____|",
    options: OPTIONS,
    pre_initialize_bindings: Some(pre_initialize_bindings),
    post_initialize_bindings: None,
    pre_initialize_cwd: None,
    post_initialize_cwd: None,
    pre_initialize_exe: None,
    post_initialize_exe: Some(post_initialize_exe),
};

/// `get_proot_cli()`.
pub fn get_proot_cli() -> &'static Cli {
    &PROOT_CLI
}
