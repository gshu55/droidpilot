use super::*;

#[test]
fn checking_and_installing_are_exclusive_but_an_offer_needs_confirmation() {
    for phase in [Phase::Checking, Phase::Downloading(50), Phase::Installing] {
        assert!(phase.busy());
    }
    assert!(!Phase::Idle.busy());
    assert!(!Phase::Available.busy());
    assert_eq!(Phase::Available.label(), "下载并安装");
}

#[cfg(feature = "window-tests")]
#[gpui::test]
fn empty_channel_and_failed_checks_return_to_idle(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext;
    cx.update(|app| {
        let updater = app.new(|cx| Updater::new(cx));
        for (result, expected) in [
            (Ok(Check::NoRelease), "当前平台暂无发布版本"),
            (Ok(Check::Current), "已是最新版本"),
            (
                Err(anyhow::anyhow!("网络不可用")),
                "检查更新失败 · 网络不可用",
            ),
        ] {
            updater.update(app, |v, cx| {
                v.phase = Phase::Checking;
                v.checked(result, cx);
                assert_eq!(v.phase, Phase::Idle);
                assert!(v.pending.is_none());
                assert_eq!(v.toasts.message(cx).as_deref(), Some(expected));
            });
        }
    });
}
