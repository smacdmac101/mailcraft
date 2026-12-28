// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Personal build uses manual updates. Even a well-formed helper request must be refused
//! before the installer, a restart or the helper log can be reached.

use std::process::Command;

#[test]
fn personal_refuses_the_update_helper_before_it_can_touch_either_installation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (official, personal) = if cfg!(target_os = "macos") {
        (root.join("Library/Application Support/MailCraft"), root.join("Library/Application Support/MailCraft Personal"))
    } else if cfg!(windows) {
        (root.join("MailCraft"), root.join("MailCraft Personal"))
    } else {
        (root.join("mailcraft"), root.join("mailcraft-personal"))
    };
    for settings in [&official, &personal] {
        std::fs::create_dir_all(settings.join("logs")).unwrap();
        std::fs::write(settings.join("logs/mailcraft.log"), "the program's own").unwrap();
    }
    // No such installer, and no such program to start after it.
    let status = Command::new(env!("CARGO_BIN_EXE_mailcraft"))
        .args(["--finish-update".into(), root.join("gone.msi").into_os_string()])
        .args([&"0".repeat(64), "0.4.3", "0.5.0", "forward"])
        .arg(root.join("gone-program"))
        .envs(["HOME", "XDG_CONFIG_HOME", "APPDATA"].map(|name| (name, root)))
        .env_remove("MAILCRAFT_NO_PREFS")
        .env_remove("RUST_LOG")
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(2));
    for settings in [&official, &personal] {
        assert!(!settings.join("update-helper").exists());
        assert_eq!(std::fs::read_to_string(settings.join("logs/mailcraft.log")).unwrap(), "the program's own");
    }
}
