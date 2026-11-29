use super::*;
use crate::{config::ConfirmLoginDirectoryError, login_ui::authorization::AuthorizationFailure};
use agentelier_agent::codex_oauth::{
    AuthorizationError, CredentialDirectoryError, CredentialStoreError, RefreshError,
};
use agentelier_bridge::LoginError;

#[test]
fn displays_specific_login_failures_and_account_unavailability() {
    let mut app = App::new();
    app.init_resource::<ErrorUi>()
        .add_message::<DirectorySelectionFailed>()
        .add_message::<AuthorizationFailed>()
        .add_message::<AgentMessage>()
        .add_systems(Update, collect_failures);

    for error in [
        ConfirmLoginDirectoryError::Directory(CredentialDirectoryError::Missing),
        ConfirmLoginDirectoryError::Save,
    ] {
        app.world_mut()
            .write_message(DirectorySelectionFailed(error));
    }
    for reason in [
        LoginError::Authorization(AuthorizationError::Listen),
        LoginError::Authorization(AuthorizationError::Denied),
        LoginError::Authorization(AuthorizationError::TimedOut),
        LoginError::Authorization(AuthorizationError::InvalidCallback),
        LoginError::Save(CredentialStoreError::Write),
    ] {
        app.world_mut()
            .write_message(AuthorizationFailed(AuthorizationFailure::Login(reason)));
    }
    let invalid = AccountUnavailable::Restore(CredentialStoreError::Invalid);
    app.world_mut()
        .write_message(AgentMessage(ConnectionEvent::Restored(
            AccountState::Unavailable(invalid),
        )));
    app.world_mut()
        .write_message(AgentMessage(ConnectionEvent::Restored(
            AccountState::SignedOut,
        )));
    for reason in [
        RefreshError::Reauthorize,
        RefreshError::Reauthorize,
        RefreshError::IdentityChanged,
    ] {
        app.world_mut()
            .write_message(AgentMessage(ConnectionEvent::AccountChanged(
                AccountState::Unavailable(AccountUnavailable::Refresh(reason)),
            )));
    }
    app.update();

    let errors = app.world().resource::<ErrorUi>();
    assert_eq!(
        errors
            .pending
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        [
            "登录凭据目录不存在",
            "无法将登录凭据目录保存到应用配置",
            "无法监听本机 Codex 授权回调",
            "用户拒绝了 Codex 浏览器授权",
            "Codex 浏览器授权超时",
            "本次 Codex 授权的回调参数无效",
            "登录凭据保存失败（无法保存 Codex 凭据）",
            "Codex 凭据文件的格式或内容无效",
            "Codex 续期授权已失效，请重新登录",
            "续期返回了不同的账号或工作区，请重新登录",
        ],
    );
}
