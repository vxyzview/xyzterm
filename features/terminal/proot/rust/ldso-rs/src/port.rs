//! The Rust port of `execve/ldso.c`: safe Rust; `lib.rs` exports each function under its C name.
//!
//! Replace each `unimplemented!` with the port of the C function. C has no error channel:
//! return what the C code returns, and never panic (a panic aborts at the C boundary).

#![forbid(unsafe_code)]

/// Port of `bool is_env_name(const char *variable, const char *name)` (`execve/ldso.c:40`).
///
/// `variable`: the bytes of the C string, without its NUL; `None` for `NULL`.
///
/// `name`: the bytes of the C string, without its NUL; `None` for `NULL`.
pub fn is_env_name(variable: Option<&[u8]>, name: Option<&[u8]>) -> bool {
    // C dereferences both strings; a NULL there is a crash, which is recorded
    // as `crash:` and passes any result. Treat NULL as "no match".
    let (Some(variable), Some(name)) = (variable, name) else {
        return false;
    };
    let length = name.len();
    variable.first() == name.first()
        && length < variable.len()
        && variable.get(length) == Some(&b'=')
        && variable[..length] == *name
}
