// Port of `cli/cli.c`: the option table, the command-line parser, and the
// configuration steps that run after it (bindings, cwd, exe).

use std::ffi::{CStr, CString};
use std::os::raw::c_int;

use crate::note::{self, Origin, ERROR, INFO, WARNING};
use crate::path;
use crate::path::binding;
use crate::tracee::Tracee;

/// One alias of a command-line option, e.g. `-r value` and `--rootfs=value`.
pub struct Argument {
    pub name: Option<&'static str>,
    pub separator: u8,
    pub value: Option<&'static str>,
}

/// One command-line option, with all its aliases.
pub struct OptionDef {
    pub class: &'static str,
    pub arguments: &'static [Argument],
    pub handler: Option<Handler>,
    pub description: &'static str,
    pub detail: &'static str,
}

/// `option_handler()`: `value` is `None` for options that take none.
pub type Handler = fn(&mut Tracee, &'static Cli, Option<&[u8]>) -> c_int;

/// `config_hook()`: runs between the configuration steps.
pub type ConfigHook = fn(&mut Tracee, &'static Cli, &[Vec<u8>], usize) -> c_int;

pub struct Cli {
    pub version: &'static str,
    pub name: &'static str,
    pub subtitle: &'static str,
    pub synopsis: &'static str,
    pub colophon: &'static str,
    pub logo: &'static str,
    pub options: &'static [OptionDef],
    pub pre_initialize_bindings: Option<ConfigHook>,
    pub post_initialize_bindings: Option<ConfigHook>,
    pub pre_initialize_cwd: Option<ConfigHook>,
    pub post_initialize_cwd: Option<ConfigHook>,
    pub pre_initialize_exe: Option<ConfigHook>,
    pub post_initialize_exe: Option<ConfigHook>,
}

/// `exit_failure`: `-V`/`-h` exit successfully.
pub static mut EXIT_FAILURE_ON_ERROR: bool = true;

fn print_usage(tracee: &mut Tracee, cli: &'static Cli, detailed: bool) {
    let mut current_class = "none";

    if detailed {
        println!("{} {}: {}.\n", cli.name, cli.version, cli.subtitle);
    }
    println!("Usage:\n  {}", cli.synopsis);
    if detailed {
        println!();
    }

    for option in cli.options {
        for (j, argument) in option.arguments.iter().enumerate() {
            let Some(name) = argument.name else {
                if detailed {
                    println!();
                }
                println!("\t{}", option.description);
                if detailed {
                    if !option.detail.is_empty() {
                        println!("\n{}\n", option.detail);
                    } else {
                        println!();
                    }
                }
                break;
            };
            if !detailed && j != 0 {
                // Only the first alias is shown in the short usage.
                continue;
            }
            if option.class != current_class {
                current_class = option.class;
                println!("\n{}:", current_class);
            }
            if j == 0 {
                print!("  {}", name);
            } else {
                print!(", {}", name);
            }
            if argument.separator != 0 {
                print!(
                    "{}*{}*",
                    argument.separator as char,
                    argument.value.unwrap_or("")
                );
            } else if !detailed {
                print!("\t");
            }
        }
        println!();
    }

    let _ = crate::extension::notify_extensions(tracee, crate::extension::Event::PrintUsage(detailed));
    if detailed {
        println!("{}", cli.colophon);
    }
}

fn print_version(cli: &'static Cli) {
    println!("{} {}\n", cli.logo, cli.version);
    println!(
        "built-in accelerators: process_vm = yes, seccomp_filter = yes"
    );
}

fn print_execve_help(tracee: &mut Tracee, argv0: &[u8], status: c_int) {
    note::note(
        Some(tracee),
        ERROR,
        Origin::System,
        &format!("execve(\"{}\")", String::from_utf8_lossy(argv0)),
    );

    let preload = std::env::var_os("LD_PRELOAD");
    if status == -libc::ENOENT
        && preload
            .as_deref()
            .map(|v| v.to_string_lossy().contains("libtermux-exec.so"))
            .unwrap_or(false)
    {
        note::note(Some(tracee), INFO, Origin::User,
"It seems that termux-exec is active and is prepending /data/data/com.termux/... to executable paths\n\
If this is path is not available inside proot, please \"unset LD_PRELOAD\"");
        return;
    }

    if status == -libc::EPERM && std::env::var_os("PROOT_NO_SECCOMP").is_none() {
        note::note(Some(tracee), INFO, Origin::User,
"It seems your kernel contains this bug: https://bugs.launchpad.net/ubuntu/+source/linux/+bug/1202161\n\
To workaround it, set the env. variable PROOT_NO_SECCOMP to 1.");
        return;
    }

    note::note(Some(tracee), INFO, Origin::User, "possible causes:\n\
  * the program is a script but its interpreter (eg. /bin/sh) was not found;\n\
  * the program is an ELF but its interpreter (eg. ld-linux.so) was not found;\n\
  * the program is a foreign binary but qemu was not specified;\n\
  * qemu does not work correctly (if specified);\n\
  * the loader was not found or doesn't work.");
}

fn print_error_separator(tracee: &mut Tracee, argument: &Argument) {
    if argument.separator == 0 {
        note::note(
            Some(tracee),
            ERROR,
            Origin::User,
            &format!("option '{}' expects no value.", argument.name.unwrap_or("")),
        );
    } else {
        note::note(
            Some(tracee),
            ERROR,
            Origin::User,
            &format!(
                "option '{}' and its value must be separated by '{}'.",
                argument.name.unwrap_or(""),
                argument.separator as char
            ),
        );
    }
}

fn print_argv(tracee: &mut Tracee, prompt: &str, argv: &[Vec<u8>]) {
    let mut string = String::new();
    string.push_str(prompt);
    string.push_str(" =");
    for arg in argv {
        string.push(' ');
        string.push_str(&String::from_utf8_lossy(arg));
    }

    note::note(Some(tracee), INFO, Origin::User, &string);
}

fn print_argv_qemu(tracee: &mut Tracee, prompt: &str) {
    let mut argv = Vec::new();
    if !tracee.qemu.is_null() {
        for index in 0.. {
            let arg = unsafe { *tracee.qemu.add(index) };
            if arg.is_null() {
                break;
            }
            argv.push(unsafe { CStr::from_ptr(arg) }.to_bytes().to_vec());
        }
    }
    print_argv(tracee, prompt, &argv);
}

fn print_config(tracee: &mut Tracee, argv: &[Vec<u8>]) {
    if tracee.verbose <= 0 {
        return;
    }

    if !tracee.qemu.is_null() {
        note::note(
            Some(tracee),
            INFO,
            Origin::User,
            &format!("host rootfs = {}", crate::compat::HOST_ROOTFS),
        );
    }

    if !tracee.glue.is_empty() {
        note::note(
            Some(tracee),
            INFO,
            Origin::User,
            &format!("glue rootfs = {}", String::from_utf8_lossy(&tracee.glue)),
        );
    }

    note::note(
        Some(tracee),
        INFO,
        Origin::User,
        &format!("exe = {}", String::from_utf8_lossy(&tracee.exe)),
    );
    print_argv(tracee, "argv", argv);
    print_argv_qemu(tracee, "qemu");
    note::note(
        Some(tracee),
        INFO,
        Origin::User,
        &format!(
            "initial cwd = {}",
            String::from_utf8_lossy(&crate::path::tracee_fs(tracee).cwd.clone())
        ),
    );
    note::note(
        Some(tracee),
        INFO,
        Origin::User,
        &format!("verbose level = {}", tracee.verbose),
    );

    let _ = crate::extension::notify_extensions(tracee, crate::extension::Event::PrintConfig);
}

/// `initialize_cwd()`: canonicalize the initial working directory.
fn initialize_cwd(tracee: &mut Tracee) -> c_int {
    let cwd = crate::path::tracee_fs(tracee).cwd.clone();
    let base: Vec<u8> = if cwd.first() != Some(&b'/') {
        match path::getcwd2(tracee) {
            Ok(cwd) => cwd,
            Err(status) => {
                note::note(
                    Some(tracee),
                    ERROR,
                    Origin::Internal,
                    &format!("getcwd: {}", strerror(-status)),
                );
                return -1;
            }
        }
    } else {
        b"/".to_vec()
    };

    let path2 = match path::join_paths(&[&base, &cwd, b"."]) {
        Ok(path) => path,
        Err(status) => {
            note::note(
                Some(tracee),
                ERROR,
                Origin::Internal,
                &format!("getcwd: {}", strerror(-status)),
            );
            return -1;
        }
    };

    let mut path = b"/".to_vec();
    let mut user_path = path2.clone();
    let status = path::canon::canonicalize_full(tracee, &mut user_path, true, &mut path);
    if status < 0 {
        note::note(
            Some(tracee),
            WARNING,
            Origin::User,
            &format!(
                "can't chdir(\"{}\") in the guest rootfs: {}",
                String::from_utf8_lossy(&path2),
                strerror(-status)
            ),
        );
        note::note(
            Some(tracee),
            INFO,
            Origin::User,
            "default working directory is now \"/\"",
        );
        path = b"/".to_vec();
    }
    crate::path::chop_finality(&mut path);

    crate::path::tracee_fs_mut(tracee).cwd = path;
    // Keep this special environment variable consistent.
    unsafe {
        let pwd = CString::new(crate::path::tracee_fs(tracee).cwd.clone().clone()).unwrap_or_default();
        libc::setenv(c"PWD".as_ptr(), pwd.as_ptr(), 1);
    }

    0
}

/// `initialize_exe()`: canonicalize the guest path of the program to run.
fn initialize_exe(tracee: &mut Tracee, exe: Option<&[u8]>) -> c_int {
    let exe = exe.unwrap_or(b"/bin/sh");
    let paths = tracee.reconf.paths.clone();
    let path_list: Option<Vec<&[u8]>> = paths
        .as_ref()
        .map(|list| list.iter().map(|p| p.as_slice()).collect());

    match path::which(Some(tracee), path_list.as_deref(), exe) {
        Ok(path) => {
            tracee.exe = path;
            0
        }
        Err(_) => -1,
    }
}

fn hook(
    hook: Option<ConfigHook>,
    tracee: &mut Tracee,
    cli: &'static Cli,
    argv: &[Vec<u8>],
    cursor: usize,
) -> Result<usize, ()> {
    match hook {
        None => Ok(cursor),
        Some(hook) => {
            let status = hook(tracee, cli, argv, cursor);
            if status < 0 {
                Err(())
            } else {
                Ok(status as usize)
            }
        }
    }
}

/// `parse_config()`: parse the options and configure `tracee`.  Returns
/// the index of the command inside `argv`, or `-1`.
pub fn parse_config(
    tracee: &mut Tracee,
    cli: &'static Cli,
    argv: &[Vec<u8>],
) -> c_int {
    let mut handler: Option<Handler> = None;
    let mut cursor;

    // `cli.name` is a Rust string without a NUL terminator, while every
    // consumer reads tool_name as a C string; keep a terminated copy alive
    // for the whole process instead of over-reading adjacent .rodata.
    tracee.tool_name = CString::new(cli.name)
        .expect("tool name contains a NUL")
        .into_raw();

    if argv.len() == 1 {
        print_usage(tracee, cli, false);
        return -1;
    }

    let mut i = 1;
    while i < argv.len() {
        let arg = argv[i].clone();

        // The current argument is the value of the previous option.
        if let Some(pending) = handler {
            if pending(tracee, cli, Some(&arg)) < 0 {
                return -1;
            }
            handler = None;
            i += 1;
            continue;
        }

        if arg.first() != Some(&b'-') {
            break; // End of PRoot options.
        }

        let mut known = false;
        'options: for option in cli.options {
            for argument in option.arguments {
                let Some(name) = argument.name else { break };
                let name = name.as_bytes();
                if !arg.starts_with(name) {
                    continue;
                }

                // Avoid ambiguities.
                if arg.len() > name.len() && arg[name.len()] != argument.separator {
                    print_error_separator(tracee, argument);
                    return -1;
                }

                // No option value.
                if argument.value.is_none() {
                    let status = (option.handler.unwrap())(tracee, cli, None);
                    if status < 0 {
                        return -1;
                    }
                    known = true;
                    break 'options;
                }

                // Value coalesced with its option.
                if argument.separator != 0
                    && arg.get(name.len()) == Some(&argument.separator)
                {
                    let status =
                        (option.handler.unwrap())(tracee, cli, Some(&arg[name.len() + 1..]));
                    if status < 0 {
                        return -1;
                    }
                    known = true;
                    break 'options;
                }

                // Avoid ambiguities.
                if argument.separator != b' ' {
                    print_error_separator(tracee, argument);
                    return -1;
                }

                // Short option with a separated value.
                handler = option.handler;
                known = true;
                break 'options;
            }
        }

        if !known {
            note::note(
                Some(tracee),
                ERROR,
                Origin::User,
                &format!("unknown option '{}'.", String::from_utf8_lossy(&arg)),
            );
            return -1;
        }

        if handler.is_some() && i == argv.len() - 1 {
            note::note(
                Some(tracee),
                ERROR,
                Origin::User,
                &format!("missing value for option '{}'.", String::from_utf8_lossy(&arg)),
            );
            return -1;
        }
        i += 1;
    }
    cursor = i;

    let Ok(next) = hook(cli.pre_initialize_bindings, tracee, cli, argv, cursor) else {
        return -1;
    };
    cursor = next;

    // The guest rootfs is now known: the user bindings can be canonicalized.
    if binding::initialize_bindings(tracee) < 0 {
        return -1;
    }

    let hooks = [
        cli.post_initialize_bindings,
        cli.pre_initialize_cwd,
    ];
    for hook_fn in hooks {
        let Ok(next) = hook(hook_fn, tracee, cli, argv, cursor) else {
            return -1;
        };
        cursor = next;
    }

    // Bindings are installed: the cwd can be canonicalized.
    if initialize_cwd(tracee) < 0 {
        return -1;
    }

    let hooks = [cli.post_initialize_cwd, cli.pre_initialize_exe];
    for hook_fn in hooks {
        let Ok(next) = hook(hook_fn, tracee, cli, argv, cursor) else {
            return -1;
        };
        cursor = next;
    }

    let exe = argv.get(cursor).map(|arg| arg.as_slice());
    if initialize_exe(tracee, exe) < 0 {
        return -1;
    }

    let Ok(next) = hook(cli.post_initialize_exe, tracee, cli, argv, cursor) else {
        return -1;
    };
    cursor = next;

    print_config(tracee, &argv[cursor..]);

    cursor as c_int
}

/// `parse_integer_option()`: parse `value` into `variable`.
pub fn parse_integer_option(
    tracee: &mut Tracee,
    variable: &mut c_int,
    value: &[u8],
    option: &str,
) -> c_int {
    let text = String::from_utf8_lossy(value);
    match text.trim().parse::<i32>() {
        Ok(parsed) => {
            *variable = parsed;
            0
        }
        Err(_) => {
            note::note(
                Some(tracee),
                ERROR,
                Origin::User,
                &format!("option `{}` expects an integer value.", option),
            );
            -1
        }
    }
}

/// `expand_front_variable()`: expand a leading `$VAR` in `string`.
pub fn expand_front_variable(string: &[u8]) -> Vec<u8> {
    if string.first() != Some(&b'$') {
        return string.to_vec();
    }

    let suffix = string.iter().position(|&c| c == b'/');
    let name = match suffix {
        None => &string[1..],
        Some(index) => {
            if index <= 1 {
                return string.to_vec();
            }
            &string[1..index]
        }
    };

    let name = String::from_utf8_lossy(name).to_string();
    let Some(expanded) = std::env::var_os(&name) else {
        return string.to_vec();
    };

    let mut result = expanded.to_string_lossy().into_owned().into_bytes();
    if let Some(index) = suffix {
        result.extend_from_slice(&string[index..]);
    }
    result
}

/// `strerror(-status)` without the `Unknown error` clutter.
pub fn strerror(status: i32) -> String {
    unsafe {
        let message = libc::strerror(status);
        if message.is_null() {
            format!("error {}", status)
        } else {
            CStr::from_ptr(message).to_string_lossy().into_owned()
        }
    }
}

/// `launch_process()` failure help, exposed for `main()`.
pub fn print_execve_help_for_main(tracee: &mut Tracee, argv0: &[u8], status: c_int) {
    print_execve_help(tracee, argv0, status);
}

/// `print_version_for_main()`: `-V` output.
pub fn print_version_for_main(cli: &'static Cli) {
    print_version(cli);
}

/// `print_usage_for_main()`: `-h` output.
pub fn print_usage_for_main(tracee: &mut Tracee, cli: &'static Cli, detailed: bool) {
    print_usage(tracee, cli, detailed);
}
