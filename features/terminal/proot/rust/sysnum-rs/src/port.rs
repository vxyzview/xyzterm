//! The Rust port of `syscall/sysnum.c`: safe Rust; `lib.rs` exports each function under its C name.
//!
//! Replace each `unimplemented!` with the port of the C function. C has no error channel:
//! return what the C code returns, and never panic (a panic aborts at the C boundary).

#![forbid(unsafe_code)]

use crate::sysnum;

/// Port of `word_t detranslate_sysnum(Abi abi, Sysnum sysnum)` (`syscall/sysnum.c:104`).
pub fn detranslate_sysnum(abi: std::ffi::c_int, sysnum: std::ffi::c_int) -> std::ffi::c_ulong {
    // SYSCALL_AVOIDER is (word_t) -1 on AArch64: "Syscall -2 appears to cause
    // some odd side effects, use -1" (arch.h).
    const SYSCALL_AVOIDER: std::ffi::c_ulong = std::ffi::c_ulong::MAX;
    const ABI_DEFAULT: std::ffi::c_int = 0;
    const ABI_2: std::ffi::c_int = 1;
    // PR_void is 0, the first entry of the Sysnum enum.
    const PR_VOID: std::ffi::c_int = 0;

    // Very special case.
    if sysnum == PR_VOID {
        return SYSCALL_AVOIDER;
    }

    // The tables are sparse in C: an architecture number they do not list
    // reads as PR_void (0), so a lookup for PR_void must not find one of
    // those holes. (sysnums-arm.h has [ 222 ] = PR_void.)

    // On AArch64, ABI_DEFAULT (0) is arm64 and ABI_2 (1) is the ARM 32-bit
    // table (tracee/abi.h). get_sysnums() asserts on any other abi; with
    // NDEBUG it leaves the table unset, so treat it as no table and answer
    // SYSCALL_AVOIDER.
    let found = match abi {
        ABI_DEFAULT => find_in(&SYSNUMS_ARM64, sysnum),
        ABI_2 => find_in(&SYSNUMS_ARM, sysnum),
        _ => None,
    };

    match found {
        Some(arch_number) => std::ffi::c_ulong::from(arch_number),
        None => SYSCALL_AVOIDER,
    }
}

fn find_in(table: &[(u16, u16)], sysnum: std::ffi::c_int) -> Option<u16> {
    table
        .iter()
        .find_map(|&(arch, e)| (std::ffi::c_int::from(e) == sysnum).then_some(arch))
}

// The sysnum tables are generated from the C tables: each pair is (arch number,
// PR_<name> index in syscall/sysnums.list). Several arch numbers can share one
// index; the C loop returns the first, so the pairs stay in arch order.
#[rustfmt::skip]
const SYSNUMS_ARM64: [(u16, u16); 289] = [
    (0, 153), (1, 151), (2, 154), (3, 150), (4, 152), (5, 350), (6, 178), (7, 89),
    (8, 142), (9, 168), (10, 82), (11, 172), (12, 173), (13, 84), (14, 278), (15, 176),
    (16, 87), (17, 109), (18, 175), (19, 60), (20, 53), (21, 54), (22, 56), (23, 49),
    (24, 51), (25, 79), (26, 148), (27, 146), (28, 149), (29, 155), (30, 159), (31, 158),
    (32, 85), (33, 190), (34, 188), (35, 412), (36, 381), (37, 170), (38, 280), (39, 409),
    (40, 197), (41, 242), (42, 221), (43, 373), (44, 96), (45, 402), (46, 100), (47, 69),
    (48, 65), (49, 31), (50, 72), (51, 35), (52, 73), (53, 74), (54, 78), (55, 76),
    (56, 232), (57, 43), (58, 421), (59, 241), (60, 264), (61, 111), (62, 177), (63, 265),
    (64, 429), (65, 270), (66, 430), (67, 249), (68, 260), (69, 250), (70, 261), (71, 313),
    (72, 257), (73, 247), (74, 361), (75, 424), (76, 369), (77, 389), (78, 269), (79, 95),
    (80, 93), (81, 382), (82, 98), (83, 81), (84, 383), (85, 397), (86, 399), (87, 398),
    (88, 418), (89, 14), (90, 29), (91, 30), (92, 239), (93, 63), (94, 64), (95, 427),
    (96, 321), (97, 413), (98, 102), (99, 319), (100, 106), (101, 219), (102, 120), (103, 332),
    (104, 163), (105, 145), (106, 48), (107, 392), (108, 395), (109, 394), (110, 396), (111, 393),
    (112, 40), (113, 38), (114, 37), (115, 39), (116, 388), (117, 258), (118, 302), (119, 303),
    (120, 298), (121, 297), (122, 300), (123, 295), (124, 304), (125, 293), (126, 294), (127, 299),
    (128, 283), (129, 165), (130, 401), (131, 390), (132, 358), (133, 290), (134, 285), (135, 287),
    (136, 286), (137, 291), (138, 288), (139, 289), (140, 335), (141, 127), (142, 271), (143, 336),
    (144, 327), (145, 342), (146, 348), (147, 340), (148, 131), (149, 338), (150, 129), (151, 325),
    (152, 323), (153, 400), (154, 334), (155, 122), (156, 135), (157, 345), (158, 118), (159, 329),
    (160, 410), (161, 331), (162, 322), (163, 133), (164, 344), (165, 134), (166, 407), (167, 248),
    (168, 108), (169, 139), (170, 347), (171, 16), (172, 124), (173, 126), (174, 140), (175, 114),
    (176, 116), (177, 112), (178, 138), (179, 387), (180, 205), (181, 208), (182, 207), (183, 206),
    (184, 204), (185, 203), (186, 211), (187, 210), (188, 212), (189, 213), (190, 309), (191, 308),
    (192, 311), (193, 310), (194, 355), (195, 353), (196, 352), (197, 354), (198, 366), (199, 368),
    (200, 24), (201, 171), (202, 11), (203, 44), (204, 136), (205, 121), (206, 317), (207, 273),
    (208, 346), (209, 137), (210, 356), (211, 316), (212, 276), (213, 266), (214, 27), (215, 217),
    (216, 209), (217, 15), (218, 282), (219, 164), (220, 41), (221, 61), (222, 194), (223, 67),
    (224, 379), (225, 378), (226, 201), (227, 214), (228, 191), (229, 215), (230, 193), (231, 216),
    (232, 186), (233, 181), (234, 277), (235, 182), (236, 105), (237, 318), (238, 185), (239, 200),
    (240, 292), (241, 238), (242, 12), (243, 274), (244, 20), (260, 426), (261, 252), (262, 70),
    (263, 71), (264, 218), (265, 229), (266, 36), (267, 385), (268, 333), (269, 315), (270, 253),
    (271, 254), (272, 161), (273, 83), (274, 301), (275, 296), (276, 281), (277, 305), (278, 128),
    (279, 184), (280, 25), (281, 62), (282, 415), (283, 183), (284, 192), (285, 45), (286, 251),
    (287, 262), (288, 245), (289, 243), (290, 244), (291, 375), (428, 230), (429, 199), (430, 91),
    (431, 88), (432, 90), (433, 92), (435, 42), (437, 233), (439, 66), (442, 198), (452, 75),
    (467, 231),
];
#[rustfmt::skip]
const SYSNUMS_ARM: [(u16, u16); 368] = [
    (0, 283), (1, 63), (2, 86), (3, 265), (4, 429), (5, 228), (6, 43), (8, 46),
    (9, 169), (10, 411), (11, 61), (12, 31), (14, 189), (15, 32), (16, 166), (19, 177),
    (20, 124), (21, 197), (23, 348), (24, 140), (26, 258), (29, 234), (30, 417), (33, 13),
    (34, 222), (36, 382), (37, 165), (38, 279), (39, 187), (40, 284), (41, 49), (42, 240),
    (43, 400), (45, 27), (46, 327), (47, 116), (49, 114), (50, 112), (51, 14), (52, 409),
    (54, 155), (55, 79), (57, 334), (60, 407), (61, 35), (62, 416), (63, 50), (64, 126),
    (65, 123), (66, 345), (67, 357), (70, 342), (71, 336), (72, 365), (73, 362), (74, 331),
    (75, 344), (77, 134), (78, 139), (79, 347), (80, 118), (81, 329), (83, 380), (85, 268),
    (86, 414), (87, 379), (88, 271), (91, 217), (92, 402), (93, 100), (94, 73), (95, 76),
    (96, 127), (97, 335), (99, 373), (100, 96), (103, 388), (104, 332), (105, 120), (106, 371),
    (107, 179), (108, 93), (111, 421), (114, 426), (115, 378), (116, 387), (118, 98), (119, 364),
    (120, 41), (121, 322), (122, 410), (124, 16), (125, 201), (126, 363), (128, 145), (129, 48),
    (131, 264), (132, 122), (133, 72), (134, 23), (135, 386), (136, 239), (138, 325), (139, 323),
    (140, 8), (141, 110), (142, 9), (143, 85), (144, 214), (145, 270), (146, 430), (147, 135),
    (148, 81), (149, 10), (150, 191), (151, 215), (152, 193), (153, 216), (154, 302), (155, 297),
    (156, 303), (157, 298), (158, 304), (159, 293), (160, 294), (161, 299), (162, 219), (163, 209),
    (164, 340), (165, 131), (168, 246), (169, 221), (170, 338), (171, 129), (172, 248), (173, 289),
    (174, 285), (175, 287), (176, 286), (177, 291), (178, 288), (179, 290), (180, 249), (181, 260),
    (182, 33), (183, 109), (184, 29), (185, 30), (186, 358), (187, 313), (190, 420), (191, 405),
    (192, 195), (193, 403), (194, 101), (195, 372), (196, 180), (197, 94), (198, 167), (199, 141),
    (200, 117), (201, 115), (202, 113), (203, 343), (204, 337), (205, 119), (206, 330), (207, 77),
    (208, 341), (209, 132), (210, 339), (211, 130), (212, 34), (213, 349), (214, 328), (215, 326),
    (216, 324), (217, 111), (218, 242), (219, 186), (220, 181), (221, 80), (222, 0), (224, 138),
    (225, 266), (226, 350), (227, 178), (228, 89), (229, 142), (230, 168), (231, 82), (232, 172),
    (233, 173), (234, 84), (235, 278), (236, 176), (237, 87), (238, 401), (239, 314), (240, 102),
    (241, 300), (242, 295), (243, 153), (244, 151), (245, 152), (246, 154), (247, 150), (248, 64),
    (249, 175), (250, 52), (251, 54), (252, 57), (253, 277), (256, 321), (257, 392), (258, 396),
    (259, 395), (260, 394), (261, 393), (262, 40), (263, 38), (264, 37), (265, 39), (266, 374),
    (267, 97), (268, 390), (269, 419), (270, 21), (271, 235), (272, 236), (273, 237), (274, 205),
    (275, 208), (276, 207), (277, 206), (278, 204), (279, 203), (280, 427), (281, 366), (282, 24),
    (283, 44), (284, 171), (285, 11), (286, 136), (287, 121), (288, 368), (289, 312), (290, 317),
    (291, 272), (292, 273), (293, 356), (294, 346), (295, 137), (296, 316), (297, 276), (298, 310),
    (299, 309), (300, 308), (301, 213), (302, 212), (303, 211), (304, 210), (305, 352), (306, 354),
    (307, 355), (308, 353), (309, 15), (310, 282), (311, 164), (312, 311), (313, 425), (314, 159),
    (315, 158), (316, 147), (317, 146), (318, 149), (319, 182), (320, 105), (321, 318), (322, 232),
    (323, 188), (324, 190), (325, 78), (326, 103), (327, 95), (328, 412), (329, 280), (330, 170),
    (331, 381), (332, 269), (333, 74), (334, 65), (335, 257), (336, 247), (337, 413), (338, 319),
    (339, 106), (340, 369), (341, 22), (342, 389), (343, 424), (344, 200), (345, 108), (346, 56),
    (347, 163), (348, 418), (349, 360), (350, 397), (351, 59), (352, 69), (353, 399), (354, 398),
    (355, 361), (356, 60), (357, 53), (358, 51), (359, 241), (360, 148), (361, 250), (362, 261),
    (363, 292), (364, 238), (365, 274), (366, 12), (367, 70), (368, 71), (369, 252), (370, 218),
    (371, 229), (372, 36), (373, 385), (374, 315), (375, 333), (376, 253), (377, 254), (378, 161),
    (379, 83), (380, 301), (381, 296), (382, 281), (383, 305), (384, 128), (385, 184), (386, 25),
    (387, 62), (388, 415), (389, 183), (390, 192), (391, 45), (392, 251), (393, 262), (394, 245),
    (395, 243), (396, 244), (397, 375), (417, 275), (428, 230), (429, 199), (430, 91), (431, 88),
    (432, 90), (433, 92), (435, 42), (437, 233), (439, 66), (442, 198), (452, 75), (467, 231),
];

/// Port of `stringify_sysnum()` (`syscall/sysnum.c:146`): the human readable
/// name of `sysnum`: `"void"` for PR_void, the bare name otherwise (the C
/// returns `""` past the last one, which the enum cannot represent).
pub fn stringify_sysnum(sysnum: sysnum::Sysnum) -> &'static str {
    if sysnum == sysnum::Sysnum::void {
        return "void";
    }
    sysnum.name()
}

/// Port of `translate_sysnum()` (`syscall/sysnum.c:82`): the neutral
/// `Sysnum` of the architecture number `sysnum` for `abi`, or `PR_void`.
///
/// The C table is dense, indexed by architecture number, and zero (PR_void)
/// where a number has no entry; here only the entries are kept, so a missing
/// number is PR_void. The C checks `index > length` (so the last index reads
/// past the table); here it is a missing number.
pub fn translate_sysnum(abi: std::ffi::c_int, sysnum: std::ffi::c_ulong) -> sysnum::Sysnum {
    const ABI_DEFAULT: std::ffi::c_int = 0;
    const ABI_2: std::ffi::c_int = 1;

    // get_sysnums() asserts on any other abi; with NDEBUG it leaves the table
    // unset, so treat it as no table.
    let table: &[(u16, u16)] = match abi {
        ABI_DEFAULT => &SYSNUMS_ARM64,
        ABI_2 => &SYSNUMS_ARM,
        _ => return sysnum::Sysnum::void,
    };
    let Ok(arch) = u16::try_from(sysnum) else {
        return sysnum::Sysnum::void;
    };
    match table.iter().find(|&&(number, _)| number == arch) {
        Some(&(_, neutral)) => {
            sysnum::Sysnum::from_number(i32::from(neutral)).unwrap_or(sysnum::Sysnum::void)
        }
        None => sysnum::Sysnum::void,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The PR_<name> index of a sysnums.list entry (see SYSNUMS_ARM64).
    fn pr(name: &str) -> std::ffi::c_int {
        let list = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../src/main/cpp/syscall/sysnums.list"
        ))
        .unwrap();
        let names: Vec<&str> = list
            .lines()
            .filter_map(|line| line.strip_prefix("SYSNUM("))
            .map(|rest| rest.trim_end_matches(')'))
            .collect();
        assert_eq!(names[0], "ARM_BASE");
        // PR_void is 0, then each SYSNUM(...) line follows in order.
        1 + names.iter().position(|&n| n == name).unwrap() as std::ffi::c_int
    }

    #[test]
    fn translate_is_detranslate_back() {
        // Every neutral syscall of the arm64 table is the number detranslate
        // gives it, except where an earlier arch number shares it (the C
        // tables have such duplicates, and detranslate returns the first).
        for &(arch, neutral) in &SYSNUMS_ARM64 {
            let sysnum = sysnum::Sysnum::from_number(std::ffi::c_int::from(neutral)).unwrap();
            let back = detranslate_sysnum(0, std::ffi::c_int::from(neutral));
            let first = find_in(&SYSNUMS_ARM64, std::ffi::c_int::from(neutral)).unwrap();
            assert_eq!(back, u64::from(first));
            assert_eq!(translate_sysnum(0, u64::from(arch)), sysnum);
        }
        assert_eq!(translate_sysnum(0, 9999), sysnum::Sysnum::void);
    }

    #[test]
    fn the_sysnum_enum_matches_the_list() {
        let list = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../src/main/cpp/syscall/sysnums.list"
        ))
        .unwrap();
        let names: Vec<&str> = list
            .lines()
            .filter_map(|line| line.strip_prefix("SYSNUM("))
            .map(|rest| rest.trim_end_matches(')'))
            .collect();
        assert_eq!(sysnum::ALL.len(), names.len() + 1);
        for (number, name) in names.iter().enumerate() {
            let sysnum = sysnum::ALL[number + 1];
            assert_eq!(sysnum.c_name(), format!("PR_{name}"), "{name}");
            assert_eq!(sysnum as usize, number + 1);
        }
        assert_eq!(sysnum::Sysnum::void.c_name(), "PR_void");
    }

    #[test]
    fn stringify_names_the_sysnum() {
        assert_eq!(stringify_sysnum(sysnum::Sysnum::void), "void");
        let open_the_file = sysnum::Sysnum::from_number(pr("openat")).unwrap();
        assert_eq!(stringify_sysnum(open_the_file), "openat");
        assert_eq!(stringify_sysnum(sysnum::Sysnum::r#break), "break");
    }

    #[test]
    fn detranslate_finds_the_arm64_number() {
        assert_eq!(detranslate_sysnum(0, pr("openat")), 56);
        assert_eq!(detranslate_sysnum(0, pr("read")), 63);
        assert_eq!(detranslate_sysnum(0, pr("execve")), 221);
    }

    #[test]
    fn detranslate_finds_the_arm_number() {
        assert_eq!(detranslate_sysnum(1, pr("openat")), 322);
        assert_eq!(detranslate_sysnum(1, pr("read")), 3);
        assert_eq!(detranslate_sysnum(1, pr("execve")), 11);
    }

    #[test]
    fn detranslate_answers_the_avoiders() {
        assert_eq!(detranslate_sysnum(0, 0), std::ffi::c_ulong::MAX);
        assert_eq!(detranslate_sysnum(1, 0), std::ffi::c_ulong::MAX);
        // Not in any table.
        assert_eq!(detranslate_sysnum(0, pr("getpmsg")), std::ffi::c_ulong::MAX);
    }

    #[test]
    fn an_unknown_abi_has_no_table() {
        assert_eq!(detranslate_sysnum(7, pr("openat")), std::ffi::c_ulong::MAX);
    }
}
