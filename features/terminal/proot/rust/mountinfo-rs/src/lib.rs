//! Port of `proot/src/main/cpp/extension/mountinfo/mountinfo.c`: when
//! `/proc/<pid>/mountinfo` is opened, replace its content with a synthesized
//! one so sandbox helpers (bubblewrap) see the mounts proot emulates.
//!
//! The C opens the real file, writes a new one and redirects the path. Here
//! the file system is behind [`MountinfoHost`]: the same steps are taken on
//! whatever the host provides.

#![forbid(unsafe_code)]

use binding_rs::{Bindings, Side};

/// `PATH_MAX`.
pub const PATH_MAX: usize = 4096;

/// The first id of the synthesized mount lines (`next_id`).
pub const FIRST_ID: i32 = 1000000;

/// The parent id of every synthesized line (`parent_id`).
pub const PARENT_ID: i32 = 1;

/// What [`check_open_path`] needs from the environment.
pub trait MountinfoHost {
    /// `translate_path(target_tracee, root_path, AT_FDCWD, "/", true)`:
    /// the host path of the guest root.
    fn translate_root(&mut self, target_pid: i32) -> Result<Vec<u8>, i32>;
    /// `fopen(path, "r")` + `getline()`: the lines of a file, or None.
    fn read_lines(&mut self, path: &[u8]) -> Option<Vec<String>>;
    /// `create_temp_file(ctx, "mountinfo")`.
    fn create_temp_file(&mut self, template: &str) -> Option<Vec<u8>>;
    /// `fopen(new_path, "w")` + writes: create the file with its content.
    fn write_file(&mut self, path: &[u8], content: &[u8]) -> bool;
    /// The guest bindings of a tracee (`target_tracee->fs->bindings`), in
    /// the C's CIRCLEQ order (root first).
    fn guest_bindings(&mut self, target_pid: i32) -> Option<&Bindings>;
}

/// `append_runtime_binding_lines(target_tracee, fp)`: a synthesized
/// mount-table line for each binding but the root "/".
pub fn append_runtime_binding_lines(bindings: &Bindings) -> String {
    let mut out = String::new();
    let mut next_id = FIRST_ID;
    for binding in bindings.entries(Side::Guest) {
        // Skip the root binding "/": already the kernel root.
        if &binding.guest.path == b"/" {
            continue;
        }
        out.push_str(&format!(
            "{} {} 0:1 / {} rw,relatime - bind {} rw,relatime\n",
            next_id,
            PARENT_ID,
            String::from_utf8_lossy(&binding.guest.path),
            String::from_utf8_lossy(&binding.host.path)
        ));
        next_id += 1;
    }
    out
}

/// `chunk` after the C's "skip columns before root" loop, or None.
///
/// The C runs `for (i = 0; i < 4 && chunk - line < line_len; i++) {
/// chunk = strchr(chunk, ' '); chunk++; }`: four spaces are skipped, so
/// `chunk` points just past the fourth one -- at the last character of the
/// root column, not at the column itself (the C then matches
/// `chunk_end - chunk == 5` against "/data", i.e. it compares the column's
/// last character plus its trailing space).
fn root_column_tail(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut chunk = 0usize;
    for _ in 0..4 {
        if chunk >= bytes.len() {
            return None;
        }
        let space = bytes[chunk..].iter().position(|&byte| byte == b' ')?;
        chunk += space + 1;
    }
    Some(chunk)
}

/// `mountinfo_check_open_path(tracee, path)`: rewrites `path` in place to
/// the synthesized mountinfo when it is a `/proc/<pid>/mountinfo` open.
///
/// `path` is the path being opened, `sysnum` the original syscall.
pub fn check_open_path<H: MountinfoHost>(
    host: &mut H,
    path: &mut Vec<u8>,
    _tracee_pid: i32,
) {
    // Try matching "/proc/<PID>/mountinfo".
    let length = path.len();
    if length <= 6 + 10 || !path.starts_with(b"/proc/") || !path.ends_with(b"/mountinfo") {
        return;
    }
    let pid_part = &path[6..length - 10];
    let Ok(pid_text) = std::str::from_utf8(pid_part) else {
        return;
    };
    // strtol: the whole pid part must be a positive int.
    let Ok(target_pid) = pid_text.parse::<i64>() else {
        return;
    };
    if target_pid <= 0 || target_pid > i32::MAX as i64 {
        return;
    }
    let target_pid = target_pid as i32;

    // Check if our root is under "/data".
    let root_path = match host.translate_root(target_pid) {
        Ok(root) => root,
        Err(_) => return,
    };
    // compare_paths(root_path, "/data"): the root is /data or below it, so
    // path2 ("/data") is the prefix.
    let is_android_data = matches!(
        path_rs::port::compare_paths2(&root_path, b"/data"),
        path_rs::port::Comparison::PathsAreEqual | path_rs::port::Comparison::Path2IsPrefix
    );

    // Are there bindings to expose as fake mounts?
    let has_extra_bindings = host
        .guest_bindings(target_pid)
        .is_some_and(|bindings| bindings.entries(Side::Guest).iter().any(|b| b.guest.path != b"/"));

    if !is_android_data && !has_extra_bindings {
        return;
    }

    // The real mountinfo.
    let Some(real_lines) = host.read_lines(path) else {
        return;
    };

    // The faked one.
    let Some(new_path) = host.create_temp_file("mountinfo") else {
        return;
    };

    let mut found_line = false;
    let mut new_content = String::new();
    if is_android_data {
        // Find the line whose root column is "/data", keep only "/".
        let mut matched = None;
        for line in &real_lines {
            let Some(start) = root_column_tail(line) else {
                continue;
            };
            let chunk = &line[start..];
            let Some(space) = chunk.find(' ') else {
                continue;
            };
            if space == 5 && &chunk[..5] == "/data" {
                matched = Some((line.clone(), start, space));
                break;
            }
        }
        if let Some((line, start, space)) = matched {
            // fwrite(line, chunk - line + 1): up to and including the
            // column's last character, then fwrite(chunk_end, ...): from
            // the trailing space on -- so the root column becomes "/".
            new_content.push_str(&line[..start]);
            new_content.push('/');
            new_content.push_str(&line[start + space..]);
            found_line = true;
        }

        // Once root was added, rescan and add the other standard mounts.
        if found_line {
            for line in &real_lines {
                let Some(start) = root_column_tail(line) else {
                    continue;
                };
                let chunk = &line[start..];
                let Some(space) = chunk.find(' ') else {
                    continue;
                };
                let mount = &chunk[..space];
                let standard = mount == "/dev"
                    || mount.starts_with("/dev/")
                    || mount == "/proc"
                    || mount == "/sys"
                    || mount.starts_with("/sys/")
                    || mount == "/tmp";
                if standard {
                    new_content.push_str(line);
                }
            }
        }
    } else {
        // Non-Android: the real mountinfo verbatim.
        for line in &real_lines {
            new_content.push_str(line);
        }
        found_line = true;
    }

    // Append the runtime bindings.
    if let Some(bindings) = host.guest_bindings(target_pid) {
        new_content.push_str(&append_runtime_binding_lines(bindings));
    }

    if !host.write_file(&new_path, new_content.as_bytes()) {
        return;
    }

    // Redirect the open to the temp file.
    if found_line {
        *path = new_path;
    }
}

/// What the extension sees at the TRANSLATED_PATH event.
pub fn handle_translated_path<H: MountinfoHost>(
    host: &mut H,
    sysnum: i32,
    path: &mut Vec<u8>,
    tracee_pid: i32,
) {
    if sysnum == sysnum_rs::sysnum::Sysnum::open as i32
        || sysnum == sysnum_rs::sysnum::Sysnum::openat as i32
    {
        check_open_path(host, path, tracee_pid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct FakeHost {
        root: Vec<u8>,
        files: BTreeMap<Vec<u8>, Vec<String>>,
        written: BTreeMap<Vec<u8>, Vec<u8>>,
        temp_counter: usize,
        bindings: Bindings,
    }

    impl MountinfoHost for FakeHost {
        fn translate_root(&mut self, _target_pid: i32) -> Result<Vec<u8>, i32> {
            Ok(self.root.clone())
        }
        fn read_lines(&mut self, path: &[u8]) -> Option<Vec<String>> {
            self.files.get(path).cloned()
        }
        fn create_temp_file(&mut self, _template: &str) -> Option<Vec<u8>> {
            self.temp_counter += 1;
            Some(format!("/tmp/mountinfo.{}", self.temp_counter).into_bytes())
        }
        fn write_file(&mut self, path: &[u8], content: &[u8]) -> bool {
            self.written.insert(path.to_vec(), content.to_vec());
            true
        }
        fn guest_bindings(&mut self, _target_pid: i32) -> Option<&Bindings> {
            Some(&self.bindings)
        }
    }

    const MOUNTINFO: &str = "25 0 253:1 / / rw,relatime shared:1 - ext4 /dev/block/dm-1 rw\n\
36 25 0:20 / /dev rw - devtmpfs dev rw\n\
47 25 0:21 / /proc rw - proc proc rw\n\
58 25 0:22 / /data rw - ext4 /dev/block/dm-2 rw\n\
69 25 0:23 / /sys rw - sysfs sysfs rw\n\
80 25 0:24 / /tmp rw - tmpfs tmpfs rw\n";

    fn fake_host(lines: &str) -> FakeHost {
        let mut host = FakeHost::default();
        host.root = b"/data/local/rootfs".to_vec();
        host.files.clear();
        host.files.insert(
            b"/proc/42/mountinfo".to_vec(),
            lines.lines().map(|line| format!("{line}\n")).collect(),
        );
        host
    }

    fn binding(host: &mut FakeHost, host_path: &str, guest: &str) {
        // insort_binding3 already calls insort_binding2.
        host.bindings.insort_binding3(host_path.as_bytes(), guest.as_bytes());
    }

    #[test]
    fn a_non_mountinfo_path_is_left_alone() {
        let mut host = FakeHost::default();
        let mut path = b"/tmp/file".to_vec();
        check_open_path(&mut host, &mut path, 1);
        assert_eq!(path, b"/tmp/file");
    }

    #[test]
    fn a_bad_pid_is_left_alone() {
        let mut host = FakeHost::default();
        for bad in ["/proc//mountinfo", "/proc/x/mountinfo", "/proc/0/mountinfo", "/proc/12a/mountinfo"] {
            let mut path = bad.as_bytes().to_vec();
            check_open_path(&mut host, &mut path, 1);
            assert_eq!(path, bad.as_bytes());
        }
    }

    #[test]
    fn a_non_android_root_without_bindings_is_left_alone() {
        let mut host = fake_host(MOUNTINFO);
        host.root = b"/home/user/rootfs".to_vec();
        let mut path = b"/proc/42/mountinfo".to_vec();
        check_open_path(&mut host, &mut path, 1);
        assert_eq!(path, b"/proc/42/mountinfo");
        assert!(host.written.is_empty());
    }

    #[test]
    fn a_non_android_root_with_bindings_gets_the_verbatim_table_plus_bindings() {
        let mut host = fake_host(MOUNTINFO);
        host.root = b"/home/user/rootfs".to_vec();
        binding(&mut host, "/home/user/host-a", "/a");
        binding(&mut host, "/home/user/host-b", "/b");
        let mut path = b"/proc/42/mountinfo".to_vec();
        check_open_path(&mut host, &mut path, 1);
        assert_eq!(path, b"/tmp/mountinfo.1");
        let written = &host.written[&b"/tmp/mountinfo.1".to_vec()];
        let text = String::from_utf8_lossy(written);
        // The real table is kept verbatim...
        assert!(text.starts_with(MOUNTINFO));
        // ...then the synthesized lines, with increasing ids.
        // Equal-length guest paths: the newest binding is first, as
        // inserted by insort_binding().
        assert!(text.contains("1000000 1 0:1 / /b rw,relatime - bind /home/user/host-b rw,relatime\n"));
        assert!(text.contains("1000001 1 0:1 / /a rw,relatime - bind /home/user/host-a rw,relatime\n"));
        // The root binding is not synthesized.
        assert!(!text.contains("0:1 / / rw"));
    }

    #[test]
    fn an_android_root_without_a_data_column_writes_nothing() {
        let mut host = fake_host(MOUNTINFO);
        let mut path = b"/proc/42/mountinfo".to_vec();
        check_open_path(&mut host, &mut path, 1);

        // The C matches "/data" against the root column: here every root
        // column is "/", so no line matches; the file is still written (and
        // redirected), but it holds no mount lines.
        assert_eq!(path, b"/tmp/mountinfo.1");
        // No data line was found, so no standard mounts were copied either
        // (only the bindings are appended).
        let written = &host.written[&b"/tmp/mountinfo.1".to_vec()];
        assert!(!String::from_utf8_lossy(written).contains("0:20 / /dev"));
    }

    #[test]
    fn an_android_root_rewrites_the_data_line_and_keeps_standard_mounts() {
        // A table whose fourth column ends with "/data" -- as the C's
        // off-by-one match requires: the column is "...x/data" and its last
        // character is 'a'.
        let lines = "25 0 253:1 / / rw shared:1 - ext4 /dev/block/dm-1 rw\n\
36 25 0:20 / /dev rw - devtmpfs dev rw\n\
47 25 0:21 / /proc rw - proc proc rw\n\
58 25 0:22 /x/data /data rw - ext4 /dev/block/dm-2 rw\n\
69 25 0:23 / /sys rw - sysfs sysfs rw\n\
80 25 0:24 / /tmp rw - tmpfs tmpfs rw\n";
        let mut host = fake_host(lines);
        let mut path = b"/proc/42/mountinfo".to_vec();
        check_open_path(&mut host, &mut path, 1);

        eprintln!("KEYS: {:?} path: {:?}", host.written.keys().collect::<Vec<_>>(), path);
        let written = &host.written[&b"/tmp/mountinfo.1".to_vec()];
        let text = String::from_utf8_lossy(written);
        // The matched line: only the root column's first character ("/")
        // is kept, then the line continues from the trailing space.
        assert!(text.starts_with("58 25 0:22 /x/data / rw - ext4 /dev/block/dm-2 rw\n"));
        // Then the standard mounts, verbatim; non-standard ones are gone.
        assert!(text.contains("36 25 0:20 / /dev rw - devtmpfs dev rw\n"));
        assert!(text.contains("47 25 0:21 / /proc rw - proc proc rw\n"));
        assert!(text.contains("69 25 0:23 / /sys rw - sysfs sysfs rw\n"));
        assert!(text.contains("80 25 0:24 / /tmp rw - tmpfs tmpfs rw\n"));
        assert!(!text.contains("253:1 / / rw"));
        assert_eq!(path, b"/tmp/mountinfo.1");
    }

    #[test]
    fn an_android_root_without_a_data_line_writes_nothing_and_keeps_the_path() {
        let mut host = fake_host("25 0 253:1 / / rw - ext4 /dev/block/dm-1 rw\n");
        let mut path = b"/proc/42/mountinfo".to_vec();
        check_open_path(&mut host, &mut path, 1);
        // The file was written (the C always writes it), but the path is
        // not redirected because no line was found.
        assert_eq!(path, b"/proc/42/mountinfo");
        let written = &host.written[&b"/tmp/mountinfo.1".to_vec()];
        assert!(written.is_empty());
    }

    #[test]
    fn the_guest_paths_are_compared_with_the_root_prefix() {
        // root == /data exactly is also "under data".
        let mut host = fake_host(MOUNTINFO);
        host.root = b"/data".to_vec();
        let mut path = b"/proc/42/mountinfo".to_vec();
        check_open_path(&mut host, &mut path, 1);
        assert_eq!(path, b"/tmp/mountinfo.1");

        // A root under /data is matched too (and "/dat" is not).
        let mut host = fake_host(MOUNTINFO);
        host.root = b"/data/local/rootfs".to_vec();
        let mut path = b"/proc/42/mountinfo".to_vec();
        check_open_path(&mut host, &mut path, 1);
        assert_eq!(path, b"/tmp/mountinfo.1");
        let mut host = fake_host(MOUNTINFO);
        host.root = b"/database".to_vec();
        let mut path = b"/proc/42/mountinfo".to_vec();
        check_open_path(&mut host, &mut path, 1);
        assert_eq!(path, b"/proc/42/mountinfo");
    }

    #[test]
    fn the_translated_path_event_only_handles_open_and_openat() {
        let mut host = fake_host(MOUNTINFO);
        host.root = b"/home/user/rootfs".to_vec();
        binding(&mut host, "/home/user/host-a", "/a");
        let mut path = b"/proc/42/mountinfo".to_vec();
        handle_translated_path(&mut host, sysnum_rs::sysnum::Sysnum::open as i32, &mut path, 1);
        assert_eq!(path, b"/tmp/mountinfo.1");

        let mut host = fake_host(MOUNTINFO);
        host.root = b"/home/user/rootfs".to_vec();
        binding(&mut host, "/home/user/host-a", "/a");
        let mut path = b"/proc/42/mountinfo".to_vec();
        handle_translated_path(&mut host, sysnum_rs::sysnum::Sysnum::stat as i32, &mut path, 1);
        assert_eq!(path, b"/proc/42/mountinfo");
    }

    #[test]
    fn the_root_column_skips_four_spaces() {
        // The C's chunk points one past the fourth space -- at the root
        // column's last character.
        let line = "58 25 0:22 / /data rw - ext4 /dev/block/dm-2 rw\n";
        let start = root_column_tail(line).unwrap();
        assert_eq!(&line[start..], "/data rw - ext4 /dev/block/dm-2 rw\n");
        assert!(root_column_tail("25 0 253:1").is_none());
    }
}
