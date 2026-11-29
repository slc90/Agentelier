use super::*;
use std::os::windows::fs::OpenOptionsExt;

#[test]
fn brp_ports_accept_legacy_and_custom_settings_and_reject_conflicts() {
    let legacy: AppConfig = required(ron::from_str(
        "(scale_factor: 1.25, brp_enabled: true, brp_port: 15702)",
    ));
    required(legacy.validate());
    assert_eq!(legacy.brp_render_port, 15703);
    let custom: AppConfig = required(ron::from_str(
        "(scale_factor: 1.25, brp_enabled: true, brp_port: 15703, brp_render_port: 16111)",
    ));
    required(custom.validate());
    assert_eq!((custom.brp_port, custom.brp_render_port), (15703, 16111));
    for (main, render) in [(1023, 15703), (15702, 65535), (15702, 15702)] {
        let invalid = AppConfig {
            brp_port: main,
            brp_render_port: render,
            ..AppConfig::default()
        };
        assert_eq!(
            invalid.validate().err().map(|error| error.kind()),
            Some(io::ErrorKind::InvalidData)
        );
    }
}

#[test]
fn confirmed_login_directory_survives_reload_and_manual_edits() {
    let root = required(tempfile::tempdir());
    let path = root.path().join("config.ron");
    required(fs::write(
        &path,
        "(scale_factor: 1.5, brp_enabled: false, brp_port: 16418)",
    ));
    let LoadedConfig { mut config, file } = load(path.clone());
    assert_eq!(config.login_directory, None);
    let directory = root.path().join("登录 凭据");
    required(fs::create_dir(&directory));
    assert_eq!(
        required(config.confirm_login_directory(&file, directory.clone())).0,
        directory
    );
    let mut edited = load(path.clone()).config;
    assert_eq!(edited.login_directory, Some(directory.clone()));
    assert_eq!(edited.scale_factor, 1.5);
    assert!(!edited.brp_enabled);
    assert_eq!(edited.brp_port, 16418);

    let different = root.path().join("另一个 目录");
    edited.login_directory = Some(different.clone());
    required(fs::write(&path, required(edited.serialized())));
    assert_eq!(config.login_directory, Some(directory));
    assert_eq!(load(path).config.login_directory, Some(different));
}

#[test]
fn invalid_directory_or_failed_config_write_does_not_confirm() {
    let root = required(tempfile::tempdir());
    let path = root.path().join("config.ron");
    let LoadedConfig { mut config, file } = load(path.clone());
    let missing = root.path().join("missing");
    assert!(matches!(
        config.confirm_login_directory(&file, missing),
        Err(ConfirmLoginDirectoryError::Directory(
            CredentialDirectoryError::Missing
        ))
    ));
    let guard = required(OpenOptions::new().read(true).share_mode(0).open(&path));
    assert!(matches!(
        config.confirm_login_directory(&file, root.path().to_owned()),
        Err(ConfirmLoginDirectoryError::Save)
    ));
    drop(guard);
    assert_eq!(config.login_directory, None);
    assert_eq!(load(path).config.login_directory, None);
    assert_eq!(required(fs::read_dir(root.path())).count(), 1);
}

fn required<T, E: fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|reason| panic!("Configuration test failed: {reason}"))
}
