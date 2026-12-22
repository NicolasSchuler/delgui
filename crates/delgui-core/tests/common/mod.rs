//! What more than one of these test files needs.

use std::process::Command;

/// Runs a test again in a process of its own, with this gitconfig in its home
/// and these variables. `true` is that process, which goes on to do the testing.
///
/// delta finds the gitconfig through `HOME` and nothing else, and a variable set
/// in this process would be seen by every test in it.
pub fn under_gitconfig(test: &str, gitconfig: &str, variables: &[(&str, &str)]) -> bool {
    const CHILD: &str = "DELGUI_TEST_UNDER_GITCONFIG";
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let home = std::env::temp_dir().join(format!("delgui-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".gitconfig"), gitconfig).unwrap();
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", test])
        .current_dir(&home)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env_remove("GIT_CONFIG_SYSTEM")
        .env_remove("GIT_CONFIG")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("DELTA_FEATURES")
        .env_remove("DELTA_NAVIGATE")
        .env_remove("BAT_THEME")
        .env(CHILD, "1");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_TRACE") {
            cmd.env_remove(key);
        }
    }
    cmd.envs(variables.iter().copied());
    let output = cmd.output().unwrap();
    let _ = std::fs::remove_dir_all(&home);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains(" 1 passed"),
        "{test} with {variables:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
    );
    false
}
