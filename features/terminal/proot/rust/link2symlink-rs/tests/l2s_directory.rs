//! The l2s directory operations, replayed against the C results recorded by
//! the harness's l2sdir.c (see rust/HANDOFF.md): the same tree, the same
//! sequence, the same answers and the same listing at the end.

// The C and Rust steps run in one test: PROOT_L2S_DIR is process-wide.
#[test]
fn the_c_answers_are_kept() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("l2s-dir-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let l2s = root.join("l2s");
    let plain = root.join("plain");
    std::fs::create_dir_all(&l2s).unwrap();
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::create_dir_all(l2s.join("sub")).unwrap();
    let target = root.join("target");
    std::fs::write(&target, b"").unwrap();
    // SAFETY: no other test of this binary reads or writes the variable.
    unsafe {
        std::env::set_var("PROOT_L2S_DIR", &l2s);
    }

    let dir = link2symlink_rs::L2sDirectory::open().unwrap().unwrap();
    let in_l2s = |name: &str| {
        let mut path = l2s.as_os_str().as_encoded_bytes().to_vec();
        path.extend_from_slice(format!("/{name}").as_bytes());
        path
    };
    let outside = plain.join(".l2s.a0001.8");
    let outside = outside.as_os_str().as_encoded_bytes();
    let target = target.as_os_str().as_encoded_bytes();

    // {"fn":"symlink","args":["in l2s"],"rc":0}
    assert_eq!(dir.symlink(target, &in_l2s(".l2s.a0001.7")), 0);
    // {"fn":"symlink","args":["outside"],"rc":0}
    assert_eq!(dir.symlink(target, outside), 0);
    // {"fn":"symlink","args":["in l2s again"],"rc":-1}: the C returns -1
    // with errno = EEXIST; the port returns -errno (see the method's docs).
    assert_eq!(dir.symlink(target, &in_l2s(".l2s.a0001.7")), -17);

    // {"fn":"lstat","args":["in l2s"],"rc":0,"is_link":1}
    let (_, _, mode) = dir.lstat(&in_l2s(".l2s.a0001.7")).unwrap();
    assert_eq!(mode & 0o170000, 0o120000);
    // {"fn":"lstat","args":["outside"],"rc":0}: the entry in plain/ exists.
    assert_eq!(dir.lstat(outside).map(|_| ()), Ok(()));

    // {"fn":"rename","args":["in l2s -> in l2s"],"rc":0}
    let renamed = in_l2s(".l2s.a0002.9");
    assert_eq!(dir.rename(&in_l2s(".l2s.a0001.7"), &renamed), 0);
    // {"fn":"rename","args":["in l2s -> outside"],"rc":0}
    let moved_out = plain.join(".l2s.a0002.9");
    assert_eq!(
        dir.rename(&renamed, moved_out.as_os_str().as_encoded_bytes()),
        0
    );

    // {"fn":"unlink","args":["in l2s"],"rc":0}
    assert_eq!(dir.symlink(target, &in_l2s(".l2s.b0001.1")), 0);
    assert_eq!(dir.unlink(&in_l2s(".l2s.b0001.1")), 0);
    // {"fn":"unlink","args":["missing"],"rc":-1}: the C returns -1 with
    // errno set; the port returns -errno (here -ENOENT), as documented.
    assert_eq!(dir.unlink(&in_l2s(".l2s.b0001.1")), -2);

    // A path in a subdirectory of the l2s directory is used as it is: the
    // descriptor is not involved.
    // {"fn":"symlink","args":["in l2s subdir"],"rc":0}
    let sub = in_l2s("sub/.l2s.c0001.3");
    assert_eq!(dir.symlink(target, &sub), 0);
    // {"fn":"lstat","args":["in l2s subdir"],"rc":0,"is_link":1}
    let (_, _, mode) = dir.lstat(&sub).unwrap();
    assert_eq!(mode & 0o170000, 0o120000);
    // {"fn":"unlink","args":["in l2s subdir"],"rc":0}
    assert_eq!(dir.unlink(&sub), 0);

    // {"fn":"listing","l2s":["sub"],"plain":[".l2s.a0001.8",".l2s.a0002.9"]}
    let listing = |dir: &std::path::Path| {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(listing(&l2s), vec!["sub"]);
    assert_eq!(listing(&plain), vec![".l2s.a0001.8", ".l2s.a0002.9"]);

    // SAFETY: as above.
    unsafe {
        std::env::remove_var("PROOT_L2S_DIR");
    }
    std::fs::remove_dir_all(&root).unwrap();
}
