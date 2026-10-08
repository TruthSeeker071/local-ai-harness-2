//! `find_llama_server` lookup order. One test in its own binary because it
//! changes process environment variables.

use std::path::{Path, PathBuf};

use harness_core::engine::find_llama_server;

fn make_executable(path: &Path) {
    std::fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn lookup_order_env_then_path() {
    let dir = tempfile::tempdir().unwrap();
    let from_env = dir.path().join("my-llama-server");
    make_executable(&from_env);
    let path_dir = dir.path().join("bin");
    std::fs::create_dir(&path_dir).unwrap();
    let on_path = path_dir.join(format!("llama-server{}", std::env::consts::EXE_SUFFIX));
    make_executable(&on_path);

    // SAFETY: this is the only test in this binary, so no other thread reads the environment.
    unsafe {
        std::env::set_var("PATH", &path_dir);
        std::env::set_var("LAH_LLAMA_SERVER", &from_env);
    }
    assert_eq!(find_llama_server(), Some(from_env.clone()), "env var wins");

    unsafe { std::env::set_var("LAH_LLAMA_SERVER", dir.path().join("missing")) };
    assert_eq!(find_llama_server(), Some(on_path.clone()), "a missing env path falls through to PATH");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&from_env, std::fs::Permissions::from_mode(0o644)).unwrap();
        unsafe { std::env::set_var("LAH_LLAMA_SERVER", &from_env) };
        assert_eq!(find_llama_server(), Some(on_path.clone()), "a non-executable env path is ignored");
    }

    unsafe { std::env::remove_var("LAH_LLAMA_SERVER") };
    assert_eq!(find_llama_server(), Some(on_path.clone()), "found on PATH");

    unsafe { std::env::set_var("PATH", dir.path().join("empty")) };
    assert_eq!(find_llama_server(), None::<PathBuf>, "nothing anywhere");
}
