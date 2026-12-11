//! Replays `oracle-cases.jsonl`: each line is one scenario the real C
//! `get_temp_directory()` of path/temp.c ran in, with its answer
//! (`{"scenario", "value", "ok"}`; `value` is what PROOT_TMP_DIR held, `LINK`
//! meaning a symlink the test rebuilds, `null` meaning unset).

#[test]
fn every_oracle_case_matches() {
    // The process environment is shared: keep the cases in one test.
    let base = std::env::temp_dir().join(format!("tdir-replay-{}", std::process::id()));
    let target = base.join("target");
    let link = base.join("link");
    std::fs::create_dir_all(&target).unwrap();
    let canonical = std::fs::canonicalize(&target).unwrap();

    let mut checked = 0;
    for line in include_str!("oracle-cases.jsonl")
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let (scenario, value, expected) = parse_case(line);
        // SAFETY: the cases run in one test, so no other thread reads the
        // environment while this one changes it.
        unsafe {
            match value.as_deref() {
                None => std::env::remove_var("PROOT_TMP_DIR"),
                Some("LINK") => {
                    let _ = std::fs::remove_file(&link);
                    std::os::unix::fs::symlink(&target, &link).unwrap();
                    std::env::set_var("PROOT_TMP_DIR", &link);
                }
                Some(value) => std::env::set_var("PROOT_TMP_DIR", value),
            }
        }

        let got = path_temp_rs::get_temp_directory();
        let got = got.to_str().unwrap();
        let expected = expected.replace("LINK_TARGET", canonical.to_str().unwrap());
        assert_eq!(got, expected, "scenario {scenario}");

        // The cached form answers the same.
        let cached = path_temp_rs::TempDirectory::default();
        assert_eq!(
            cached.get().to_str().unwrap(),
            expected,
            "scenario {scenario}"
        );

        checked += 1;
    }
    // SAFETY: as above, this test is the only user of the environment here.
    unsafe { std::env::remove_var("PROOT_TMP_DIR") };
    std::fs::remove_dir_all(&base).unwrap();
    assert_eq!(checked, 4, "every oracle case was replayed");
}

/// One flat JSON line: `{"scenario": "...", "value": <string|null>, "ok": "..."}`.
fn parse_case(line: &str) -> (String, Option<String>, String) {
    let mut rest = line
        .trim()
        .trim_start_matches('{')
        .trim_end_matches('}')
        .trim_start();
    let (mut scenario, mut value, mut ok) = (String::new(), None, String::new());
    while !rest.is_empty() {
        let key_end = rest[1..].find('"').unwrap() + 1;
        let key = &rest[1..key_end];
        rest = rest[key_end + 1..]
            .trim_start()
            .trim_start_matches(':')
            .trim_start();
        if let Some(stripped) = rest.strip_prefix('"') {
            let end = stripped.find('"').unwrap();
            let text = &stripped[..end];
            rest = stripped[end + 1..]
                .trim_start()
                .trim_start_matches(',')
                .trim_start();
            match key {
                "scenario" => scenario = text.to_string(),
                "value" => value = Some(text.to_string()),
                "ok" => ok = text.to_string(),
                _ => {}
            }
        } else {
            // null
            let end = rest.find(',').unwrap_or(rest.len());
            rest = rest[end..]
                .trim_start()
                .trim_start_matches(',')
                .trim_start();
        }
    }
    (scenario, value, ok)
}
