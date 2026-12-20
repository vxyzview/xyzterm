//! Port of proot's CLI framework (`cli/cli.c`, `cli/cli.h`, `cli/note.c`,
//! `cli/note.h`): the option table, the parser that matches each argument
//! against the option aliases, the usage/version printers, and the `note`
//! diagnostics.
//!
//! The C threads a `Tracee *` through everything; here the state a handler
//! needs is the [`Config`] the parser fills, and the extensions are
//! notified through a [`Extensions`] list (see `extension-rs`). The C's
//! `int` status is a [`Status`]: negative means "stop the parsing".

#![forbid(unsafe_code)]

pub mod proot;

pub use extension_rs::{ExtensionEvent, Extensions};

/// The C's `int` status for the option handlers: 0 on success, negative
/// to stop the parsing (or a positive index from the hooks).
pub type Status = i64;

/// One alias of an option (the C's `Argument`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Argument {
    /// The alias, e.g. "-r" or "--rootfs".
    pub name: &'static str,
    /// The character between the option and its value, or '\0' when the
    /// option takes no value.
    pub separator: char,
    /// The value's name for the usage, e.g. "path".
    pub value: &'static str,
}

/// The end of an alias list (the C's zero-initialized last entry).
pub const END_OF_ARGUMENTS: Argument = Argument {
    name: "",
    separator: '\0',
    value: "",
};

impl Argument {
    /// An alias for an option without a value.
    pub const fn flag(name: &'static str) -> Self {
        Self {
            name,
            separator: '\0',
            value: "",
        }
    }

    /// An alias for an option with a value, separated by `separator`.
    pub const fn with_value(name: &'static str, separator: char, value: &'static str) -> Self {
        Self {
            name,
            separator,
            value,
        }
    }

    /// Whether the option takes a value.
    pub fn has_value(&self) -> bool {
        !self.value.is_empty()
    }
}

/// A handler for an option: the C's `option_handler_t`. It gets the
/// configuration and the option's value (None for a flag).
pub type OptionHandler = fn(&mut Config, &Cli, ::core::option::Option<&str>) -> Status;

/// One option with its aliases (the C's `Option`).
#[derive(Clone, Copy)]
pub struct Option {
    /// The section of the usage this option is printed in.
    pub class: &'static str,
    /// What the option does.
    pub handler: OptionHandler,
    /// The one-line description.
    pub description: &'static str,
    /// The long description, printed by the detailed usage.
    pub detail: &'static str,
    /// The aliases, terminated by an alias with an empty name.
    pub arguments: &'static [Argument],
}

impl Option {
    /// The first alias.
    pub fn name(&self) -> &'static str {
        self.arguments
            .first()
            .map(|argument| argument.name)
            .unwrap_or("")
    }
}

/// A hook run around a parsing phase (the C's `initialization_hook_t`):
/// it gets the cursor in argv and returns the new one, or a negative
/// status.
pub type InitializationHook = fn(&mut Config, &Cli, &[String], usize) -> Status;

/// A command-line interface description (the C's `Cli`).
pub struct Cli {
    /// The tool name, "proot".
    pub name: &'static str,
    /// The version.
    pub version: &'static str,
    /// The one-line subtitle.
    pub subtitle: &'static str,
    /// The usage synopsis.
    pub synopsis: &'static str,
    /// The footer.
    pub colophon: &'static str,
    /// The banner printed with the version.
    pub logo: &'static str,
    /// Hooks run around the initialization phases.
    pub pre_initialize_bindings: ::core::option::Option<InitializationHook>,
    pub post_initialize_bindings: ::core::option::Option<InitializationHook>,
    pub pre_initialize_cwd: ::core::option::Option<InitializationHook>,
    pub post_initialize_cwd: ::core::option::Option<InitializationHook>,
    pub pre_initialize_exe: ::core::option::Option<InitializationHook>,
    pub post_initialize_exe: ::core::option::Option<InitializationHook>,
    /// The options, terminated by an option with an empty class.
    pub options: &'static [Option],
}

/// The severity of a diagnostic (the C's `Severity`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// Where a diagnostic comes from (the C's `Origin`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    User,
    System,
    Internal,
    Talloc,
}

/// A diagnostic, as `note` prints it: severity, origin, message.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Note {
    pub severity: Severity,
    pub origin: Origin,
    pub message: String,
    /// The `errno` text appended for the SYSTEM origin.
    pub errno: ::core::option::Option<String>,
}

impl Note {
    /// The text `note` writes to stderr, without the final newline.
    pub fn line(&self, tool_name: &str) -> String {
        let severity = match self.severity {
            Severity::Warning => "warning",
            Severity::Error => "error",
            Severity::Info => "info",
        };
        let mut line = format!("{tool_name} {severity}: ");
        if self.origin == Origin::Talloc {
            line.push_str("talloc: ");
        }
        line.push_str(&self.message);
        match self.origin {
            Origin::System => {
                line.push_str(": ");
                line.push_str(self.errno.as_deref().unwrap_or(""));
            }
            Origin::Talloc => {}
            Origin::Internal | Origin::User => {}
        }
        line
    }
}

/// The configuration shared by the C's tracee and the handlers: the
/// fields the CLI options set.
#[derive(Clone, Default, Debug)]
pub struct Config {
    /// The guest rootfs, or None until -r (or its default) is handled.
    pub rootfs: ::core::option::Option<String>,
    /// The bindings the user asked for, as (host, guest) pairs; the guest
    /// is None to bind at the same path.
    pub user_bindings: Vec<(String, ::core::option::Option<String>)>,
    /// The current directory in the guest, None when not specified.
    pub cwd: ::core::option::Option<String>,
    /// The qemu command, split in words.
    pub qemu: ::core::option::Option<Vec<String>>,
    /// The command to execute, as resolved by the exe phase of the CLI
    /// (the C's `tracee->exe`).
    pub initial_exe: ::core::option::Option<String>,
    /// The verboseness level.
    pub verbose: i32,
    /// Whether the process should be killed on exit.
    pub kill_on_exit: bool,
    /// The extensions to initialize, in the order the options asked.
    pub extensions: Vec<ExtensionRequest>,
    /// The diagnostics emitted so far.
    pub notes: Vec<Note>,
    /// The name of the tool, for the diagnostics.
    pub tool_name: String,
    /// The C's `exit_failure`: true until -h or -V is handled.
    pub exit_success: bool,
}

/// An extension the options asked to initialize.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ExtensionRequest {
    /// -k, the fake kernel release.
    Kompat(String),
    /// -i/-0/-S, the fake ids.
    FakeId0(String),
    /// --link2symlink.
    Link2Symlink,
    /// --sysvipc.
    Sysvipc,
    /// --ashmem-memfd.
    AshmemMemfd,
    /// -L, fix the symlink sizes.
    FixSymlinkSize,
    /// -H, hide some files.
    HiddenFiles,
    /// -p, switch the ports.
    PortSwitch,
}

impl Config {
    /// A configuration for `tool_name`, with the C's defaults (the
    /// verbose level from PROOT_VERBOSE is applied by the caller).
    pub fn new(tool_name: &str) -> Self {
        Self {
            tool_name: tool_name.to_string(),
            exit_success: false,
            ..Self::default()
        }
    }

    /// The C's `note(tracee, severity, origin, message)`: records the
    /// diagnostic (the C prints it to stderr).
    pub fn note(&mut self, severity: Severity, origin: Origin, message: impl Into<String>) {
        self.notes.push(Note {
            severity,
            origin,
            message: message.into(),
            errno: None,
        });
    }

    /// The last diagnostic.
    pub fn last_note(&self) -> ::core::option::Option<&Note> {
        self.notes.last()
    }
}

/// What `parse_config` decided.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ParseOutcome {
    /// The index of the command to launch in argv (the C's return value).
    Command(usize),
    /// The parsing failed (the C returns -1).
    Error,
    /// -h or -V was handled: the C returns -1 but sets `exit_failure` to
    /// false.
    Done,
}

/// Prints the usage of `cli`, as the C's `print_usage`.
/// What `print_usage()` reads from an option: the generic [`Option`] and
/// proot's [`proot::ProotOption`] both have it, though their handlers differ.
pub trait UsageOption {
    /// The section of the usage it is printed in.
    fn class(&self) -> &'static str;
    /// The aliases, terminated by one with an empty name.
    fn arguments(&self) -> &'static [Argument];
    /// The one-line description.
    fn description(&self) -> &'static str;
    /// The long description.
    fn detail(&self) -> &'static str;
}

impl UsageOption for Option {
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

/// Prints the usage of `cli`, as the C's `print_usage`.
pub fn print_usage(cli: &Cli, detailed: bool) -> String {
    print_usage_with(cli, cli.options, detailed)
}

/// [`print_usage`] over any option table (the C's `cli->options`).
pub fn print_usage_with<O: UsageOption>(cli: &Cli, options: &[O], detailed: bool) -> String {
    let mut out = String::new();
    let mut current_class = "none";
    if detailed {
        out.push_str(&format!(
            "{} {}: {}.\n\n",
            cli.name, cli.version, cli.subtitle
        ));
    }
    out.push_str(&format!("Usage:\n  {}\n", cli.synopsis));
    if detailed {
        out.push('\n');
    }
    for option in options {
        if option.class().is_empty() {
            break;
        }
        for (index, argument) in option.arguments().iter().enumerate() {
            if argument.name.is_empty() {
                if detailed {
                    out.push('\n');
                }
                out.push_str(&format!("\t{}\n", option.description()));
                if detailed {
                    if !option.detail().is_empty() {
                        out.push_str(&format!("\n{}\n\n", option.detail()));
                    } else {
                        out.push('\n');
                    }
                }
                break;
            }
            if option.class() != current_class {
                current_class = option.class();
                out.push_str(&format!("\n{current_class}:\n"));
            }
            if index == 0 {
                out.push_str(&format!("  {}", argument.name));
            } else {
                out.push_str(&format!(", {}", argument.name));
            }
            if argument.separator != '\0' && argument.has_value() {
                out.push_str(&format!("{}*{}*", argument.separator, argument.value));
            } else if !detailed {
                out.push('\t');
            }
        }
    }
    if detailed {
        out.push_str(&format!("{}\n", cli.colophon));
    }
    out
}

/// Prints the version of `cli`, as the C's `print_version`.
pub fn print_version(cli: &Cli, process_vm: bool, seccomp_filter: bool) -> String {
    format!(
        "{} {}\n\nbuilt-in accelerators: process_vm = {}, seccomp_filter = {}\n",
        cli.logo,
        cli.version,
        if process_vm { "yes" } else { "no" },
        if seccomp_filter { "yes" } else { "no" },
    )
}

/// The C's `print_execve_help`: what to say when the program can't be
/// executed.
pub fn execve_help(
    config: &mut Config,
    argv0: &str,
    status: i32,
    environment: &[(String, String)],
) {
    let getenv = |name: &str| {
        environment
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    config.note(
        Severity::Error,
        Origin::System,
        format!("execve(\"{argv0}\")"),
    );

    // termux-exec replaced execve with a path that doesn't exist inside
    // proot?
    if status == -2
        && getenv("LD_PRELOAD")
            .map(|preload| preload.contains("libtermux-exec.so"))
            .unwrap_or(false)
    {
        config.note(
            Severity::Info,
            Origin::User,
            "It seems that termux-exec is active and is prepending /data/data/com.termux/... to executable paths\n\
             If this is path is not available inside proot, please \"unset LD_PRELOAD\"",
        );
        return;
    }

    // Ubuntu kernel bug?
    if status == -1 && getenv("PROOT_NO_SECCOMP").is_none() {
        config.note(
            Severity::Info,
            Origin::User,
            "It seems your kernel contains this bug: https://bugs.launchpad.net/ubuntu/+source/linux/+bug/1202161\n\
             To workaround it, set the env. variable PROOT_NO_SECCOMP to 1.",
        );
        return;
    }

    config.note(
        Severity::Info,
        Origin::User,
        "possible causes:\n\
           * the program is a script but its interpreter (eg. /bin/sh) was not found;\n\
           * the program is an ELF but its interpreter (eg. ld-linux.so) was not found;\n\
           * the program is a foreign binary but qemu was not specified;\n\
           * qemu does not work correctly (if specified);\n\
           * the loader was not found or doesn't work.",
    );
}

/// The C's `print_error_separator`: an option was given a value in a way
/// its alias does not allow.
pub fn print_error_separator(config: &mut Config, argument: &Argument) {
    if argument.separator == '\0' {
        config.note(
            Severity::Error,
            Origin::User,
            format!("option '{}' expects no value.", argument.name),
        );
    } else {
        config.note(
            Severity::Error,
            Origin::User,
            format!(
                "option '{}' and its value must be separated by '{}'.",
                argument.name, argument.separator
            ),
        );
    }
}

/// The C's `print_argv`: one line with the prompt and the arguments.
pub fn print_argv(config: &mut Config, prompt: &str, argv: ::core::option::Option<&[String]>) {
    let Some(argv) = argv else {
        return;
    };
    // ARG_MAX is the buffer size; the C stops appending when it is full.
    const ARG_MAX: usize = 128 * 1024;
    let mut string = String::new();
    let mut append = |post: &str| {
        let length = ARG_MAX.saturating_sub(string.len() + post.len());
        if length == 0 {
            return false;
        }
        string.push_str(post);
        true
    };
    if !append(prompt) || !append(" =") {
        return;
    }
    for argument in argv {
        if !append(" ") || !append(argument) {
            break;
        }
    }
    config.note(Severity::Info, Origin::User, string);
}

/// The C's `print_config`: the configuration at verbose level 1 and up.
pub fn print_config(
    config: &mut Config,
    argv: ::core::option::Option<&[String]>,
    host_rootfs: &str,
    glue: ::core::option::Option<&str>,
) {
    if config.verbose <= 0 {
        return;
    }
    if config.qemu.is_some() {
        config.note(
            Severity::Info,
            Origin::User,
            format!("host rootfs = {host_rootfs}"),
        );
    }
    if let Some(glue) = glue {
        config.note(
            Severity::Info,
            Origin::User,
            format!("glue rootfs = {glue}"),
        );
    }
    let exe = config.rootfs.clone().unwrap_or_default();
    config.note(Severity::Info, Origin::User, format!("exe = {exe}"));
    print_argv(config, "argv", argv);
    let qemu = config.qemu.clone();
    print_argv(config, "qemu", qemu.as_deref());
    let cwd = config.cwd.clone().unwrap_or_default();
    config.note(Severity::Info, Origin::User, format!("initial cwd = {cwd}"));
    config.note(
        Severity::Info,
        Origin::User,
        format!("verbose level = {}", config.verbose),
    );
}

/// Parses `argv` against `cli`, calling the option handlers, then the
/// initialization hooks: the C's `parse_config`.
///
/// The bindings and the working directory are canonicalized by the
/// caller's hooks; here the hooks can do that through the [`Config`].
pub fn parse_config(config: &mut Config, cli: &Cli, argv: &[String]) -> ParseOutcome {
    config.tool_name = cli.name.to_string();
    if argv.len() == 1 {
        return ParseOutcome::Error;
    }

    let mut handler: ::core::option::Option<OptionHandler> = None;
    let mut index = 1;
    while index < argv.len() {
        let arg = &argv[index];

        // The current argument is the value of a short option.
        if let Some(pending) = handler {
            let status = pending(config, cli, Some(arg));
            if status < 0 {
                return ParseOutcome::Error;
            }
            handler = None;
            index += 1;
            continue;
        }

        if !arg.starts_with('-') {
            // End of the proot options.
            break;
        }

        let mut matched = None;
        for option in cli.options {
            if option.class.is_empty() {
                break;
            }
            for argument in option.arguments {
                if argument.name.is_empty() {
                    break;
                }
                let length = argument.name.len();
                if !arg.starts_with(argument.name) {
                    continue;
                }
                // Avoid ambiguities.
                if arg.len() > length && arg.as_bytes()[length] as char != argument.separator {
                    print_error_separator(config, argument);
                    return ParseOutcome::Error;
                }
                matched = Some((option, argument, length));
                break;
            }
            if matched.is_some() {
                break;
            }
        }

        let Some((option, argument, length)) = matched else {
            config.note(
                Severity::Error,
                Origin::User,
                format!("unknown option '{arg}'."),
            );
            return ParseOutcome::Error;
        };

        // No option value.
        if !argument.has_value() {
            let status = (option.handler)(config, cli, None);
            if status < 0 {
                return ParseOutcome::Done;
            }
        } else if arg.as_bytes().get(length).map(|&byte| byte as char) == Some(argument.separator) {
            // Value coalesced with its option.
            let status = (option.handler)(config, cli, Some(&arg[length + 1..]));
            if status < 0 {
                return ParseOutcome::Done;
            }
        } else {
            // Avoid ambiguities.
            if argument.separator != ' ' {
                print_error_separator(config, argument);
                return ParseOutcome::Error;
            }
            // Short option with a separated value.
            handler = Some(option.handler);
        }

        if handler.is_some() && index == argv.len() - 1 {
            config.note(
                Severity::Error,
                Origin::User,
                format!("missing value for option '{arg}'."),
            );
            return ParseOutcome::Error;
        }
        index += 1;
    }

    // The C's HOOK_CONFIG: the hooks may move the cursor.
    let mut cursor = index;
    for hook in [
        cli.pre_initialize_bindings,
        cli.post_initialize_bindings,
        cli.pre_initialize_cwd,
        cli.post_initialize_cwd,
        cli.pre_initialize_exe,
        cli.post_initialize_exe,
    ]
    .into_iter()
    .flatten()
    {
        let status = hook(config, cli, argv, cursor);
        if status < 0 {
            return ParseOutcome::Error;
        }
        cursor = status as usize;
    }

    ParseOutcome::Command(cursor)
}

/// The C's `parse_integer_option`: `value` as an integer, with the C
/// `strtol` rules (a prefix is enough, trailing garbage is ignored).
pub fn parse_integer_option(
    config: &mut Config,
    value: &str,
    option: &str,
) -> ::core::option::Option<i32> {
    let (number, consumed) = replace_rs::strtoll(value.as_bytes(), 10);
    if consumed == 0 {
        config.note(
            Severity::Error,
            Origin::User,
            format!("option `{option}` expects an integer value."),
        );
        return None;
    }
    Some(number as i32)
}

/// The C's `expand_front_variable`: expands the `$NAME` in front of
/// `string` from `environment`, e.g. "$HOME/.ICEauthority".
pub fn expand_front_variable(string: &str, environment: &[(String, String)]) -> String {
    if !string.starts_with('$') {
        return string.to_string();
    }
    let getenv = |name: &str| {
        environment
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    let Some(suffix) = string.find('/') else {
        return getenv(&string[1..]).unwrap_or(string).to_string();
    };
    if suffix <= 1 {
        return string.to_string();
    }
    let Some(expanded) = getenv(&string[1..suffix]) else {
        return string.to_string();
    };
    format!("{expanded}{}", &string[suffix..])
}

/// The global verboseness level the C keeps in `global_verbose_level`.
pub static GLOBAL_VERBOSE_LEVEL: std::sync::atomic::AtomicI32 =
    std::sync::atomic::AtomicI32::new(0);

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_handler(config: &mut Config, _: &Cli, value: ::core::option::Option<&str>) -> Status {
        config.cwd = value.map(str::to_string);
        0
    }

    fn help_handler(_: &mut Config, _: &Cli, _: ::core::option::Option<&str>) -> Status {
        -1
    }

    static OPTIONS: &[Option] = &[
        Option {
            class: "Regular options",
            handler: dummy_handler,
            description: "Set the working directory.",
            detail: "\tLong detail.",
            arguments: &[
                Argument::with_value("-w", ' ', "path"),
                Argument::with_value("--pwd", '=', "path"),
                END_OF_ARGUMENTS,
            ],
        },
        Option {
            class: "Regular options",
            handler: help_handler,
            description: "Print the usage.",
            detail: "",
            arguments: &[
                Argument::flag("-h"),
                Argument::flag("--help"),
                END_OF_ARGUMENTS,
            ],
        },
        Option {
            class: "",
            handler: dummy_handler,
            description: "",
            detail: "",
            arguments: &[],
        },
    ];

    fn cli() -> Cli {
        Cli {
            name: "proot",
            version: "5.1.0",
            subtitle: "chroot, mount --bind, and binfmt_misc without privilege/setup",
            synopsis: "proot [option] ... [command]",
            colophon: "Visit https://github.com/termux/proot/issues.",
            logo: "logo",
            pre_initialize_bindings: None,
            post_initialize_bindings: None,
            pre_initialize_cwd: None,
            post_initialize_cwd: None,
            pre_initialize_exe: None,
            post_initialize_exe: None,
            options: OPTIONS,
        }
    }

    #[test]
    fn a_short_option_with_a_separated_value() {
        let mut config = Config::new("proot");
        let argv: Vec<String> = ["proot", "-w", "/tmp", "/bin/sh"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        assert_eq!(
            parse_config(&mut config, &cli(), &argv),
            ParseOutcome::Command(3)
        );
        assert_eq!(config.cwd.as_deref(), Some("/tmp"));
    }

    #[test]
    fn a_long_option_with_a_coalesced_value() {
        let mut config = Config::new("proot");
        let argv: Vec<String> = ["proot", "--pwd=/tmp", "ls"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        assert_eq!(
            parse_config(&mut config, &cli(), &argv),
            ParseOutcome::Command(2)
        );
        assert_eq!(config.cwd.as_deref(), Some("/tmp"));
    }

    #[test]
    fn a_wrong_separator_is_an_error() {
        let mut config = Config::new("proot");
        let argv: Vec<String> = ["proot", "--pwd /tmp"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        assert_eq!(
            parse_config(&mut config, &cli(), &argv),
            ParseOutcome::Error
        );
        assert!(
            config
                .last_note()
                .unwrap()
                .message
                .contains("must be separated by '='")
        );
    }

    #[test]
    fn a_missing_value_is_an_error() {
        let mut config = Config::new("proot");
        let argv: Vec<String> = ["proot", "-w"].iter().map(|arg| arg.to_string()).collect();
        assert_eq!(
            parse_config(&mut config, &cli(), &argv),
            ParseOutcome::Error
        );
        assert!(
            config
                .last_note()
                .unwrap()
                .message
                .contains("missing value")
        );
    }

    #[test]
    fn an_unknown_option_is_an_error() {
        let mut config = Config::new("proot");
        let argv: Vec<String> = ["proot", "-x"].iter().map(|arg| arg.to_string()).collect();
        assert_eq!(
            parse_config(&mut config, &cli(), &argv),
            ParseOutcome::Error
        );
        assert!(
            config
                .last_note()
                .unwrap()
                .message
                .contains("unknown option")
        );
    }

    #[test]
    fn a_flag_with_a_value_is_an_error() {
        let mut config = Config::new("proot");
        let argv: Vec<String> = ["proot", "-hx"].iter().map(|arg| arg.to_string()).collect();
        assert_eq!(
            parse_config(&mut config, &cli(), &argv),
            ParseOutcome::Error
        );
        assert!(
            config
                .last_note()
                .unwrap()
                .message
                .contains("expects no value")
        );
    }

    #[test]
    fn help_stops_the_parsing_without_an_error() {
        let mut config = Config::new("proot");
        let argv: Vec<String> = ["proot", "--help", "x"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        assert_eq!(parse_config(&mut config, &cli(), &argv), ParseOutcome::Done);
    }

    #[test]
    fn no_argument_prints_the_usage() {
        let mut config = Config::new("proot");
        let argv: Vec<String> = ["proot"].iter().map(|arg| arg.to_string()).collect();
        assert_eq!(
            parse_config(&mut config, &cli(), &argv),
            ParseOutcome::Error
        );
    }

    #[test]
    fn the_usage_is_printed_as_the_c_does() {
        // The C prints the aliases of an option on one line: the first
        // with its value placeholder (or a tab), the next ones after a
        // comma, then the description on the following line.
        let usage = print_usage(&cli(), false);
        assert_eq!(
            usage,
            concat!(
                "Usage:\n  proot [option] ... [command]\n",
                "\nRegular options:\n  -w *path*, --pwd=*path*\tSet the working directory.\n",
                "  -h\t, --help\t\tPrint the usage.\n",
            )
        );
        let detailed = print_usage(&cli(), true);
        assert!(detailed.starts_with(
            "proot 5.1.0: chroot, mount --bind, and binfmt_misc without privilege/setup.\n\n"
        ));
        assert!(detailed.contains("-w *path*"));
        assert!(detailed.ends_with("Visit https://github.com/termux/proot/issues.\n"));
    }

    #[test]
    fn the_version_lists_the_accelerators() {
        let version = print_version(&cli(), true, false);
        assert_eq!(
            version,
            "logo 5.1.0\n\nbuilt-in accelerators: process_vm = yes, seccomp_filter = no\n"
        );
    }

    #[test]
    fn an_integer_option_is_parsed_like_strtol() {
        let mut config = Config::new("proot");
        assert_eq!(parse_integer_option(&mut config, "3", "-v"), Some(3));
        assert_eq!(parse_integer_option(&mut config, "  -2x", "-v"), Some(-2));
        assert_eq!(parse_integer_option(&mut config, "x", "-v"), None);
        assert!(
            config
                .last_note()
                .unwrap()
                .message
                .contains("expects an integer")
        );
    }

    #[test]
    fn the_front_variable_is_expanded() {
        let environment = vec![("HOME".to_string(), "/home/user".to_string())];
        assert_eq!(
            expand_front_variable("$HOME/x", &environment),
            "/home/user/x"
        );
        assert_eq!(expand_front_variable("$HOME", &environment), "/home/user");
        assert_eq!(
            expand_front_variable("$UNKNOWN/x", &environment),
            "$UNKNOWN/x"
        );
        assert_eq!(expand_front_variable("plain", &environment), "plain");
        assert_eq!(expand_front_variable("$HOME", &[]), "$HOME");
        // A '$' without a variable name is left alone.
        assert_eq!(expand_front_variable("$/x", &environment), "$/x");
    }

    #[test]
    fn notes_are_formatted_like_the_c() {
        let mut config = Config::new("proot");
        config.note(Severity::Warning, Origin::User, "careful");
        config.note(Severity::Error, Origin::Internal, "broken");
        config.notes.push(Note {
            severity: Severity::Error,
            origin: Origin::System,
            message: "execve(\"/bin/sh\")".to_string(),
            errno: Some("No such file or directory".to_string()),
        });
        assert_eq!(config.notes[0].line("proot"), "proot warning: careful");
        assert_eq!(config.notes[1].line("proot"), "proot error: broken");
        assert_eq!(
            config.notes[2].line("proot"),
            "proot error: execve(\"/bin/sh\"): No such file or directory"
        );
    }

    #[test]
    fn the_execve_help_mentions_termux_exec() {
        let mut config = Config::new("proot");
        let environment = vec![("LD_PRELOAD".to_string(), "/x/libtermux-exec.so".to_string())];
        execve_help(&mut config, "/bin/sh", -2, &environment);
        assert!(config.notes[1].message.contains("termux-exec"));
        let mut config = Config::new("proot");
        execve_help(&mut config, "/bin/sh", -1, &[]);
        assert!(config.notes[1].message.contains("PROOT_NO_SECCOMP"));
        let mut config = Config::new("proot");
        execve_help(&mut config, "/bin/sh", -8, &[]);
        assert!(config.notes[1].message.contains("possible causes"));
    }
}
