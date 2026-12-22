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
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .current_dir(&home)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env_remove("DELTA_FEATURES")
        .env_remove("BAT_THEME")
        .env(CHILD, "1")
        .envs(variables.iter().copied())
        .status()
        .unwrap();
    std::fs::remove_dir_all(home).unwrap();
    assert!(status.success(), "{test} with {variables:?}");
    false
}
