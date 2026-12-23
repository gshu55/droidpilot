use crate::feedback::Toasts;
use droidpilot_updater::{Check, Update};
pub use droidpilot_updater::{RESTART_ARG, VERSION};
use gpui::{App, Context};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Checking,
    Available,
    Failed,
    Downloading(u8),
    Installing,
}

impl Phase {
    pub fn label(self) -> String {
        match self {
            Self::Idle => "检查更新".into(),
            Self::Checking => "检查中…".into(),
            Self::Available => "更新并重启".into(),
            Self::Failed => "重试更新".into(),
            Self::Downloading(percent) => format!("下载 {percent}%"),
            Self::Installing => "正在重启…".into(),
        }
    }

    pub fn busy(self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading(_) | Self::Installing
        )
    }
}

pub struct Updater {
    pub phase: Phase,
    pub toasts: Toasts,
    pub pending: Option<Update>,
}

impl Updater {
    pub fn new(cx: &mut App) -> Self {
        Self {
            phase: Phase::Idle,
            toasts: Toasts::new(cx),
            pending: None,
        }
    }

    pub fn required(&self) -> bool {
        self.pending.as_ref().is_some_and(|update| update.required)
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        if !self.phase.busy() && !self.required() {
            self.pending = None;
            self.phase = Phase::Idle;
            cx.notify();
        }
    }

    pub fn start(&mut self, cx: &mut Context<Self>) {
        if self.phase.busy() {
            return;
        }
        if let Some(update) = self.pending.clone() {
            self.install(update, cx);
            return;
        }
        self.phase = Phase::Checking;
        cx.notify();
        let job = cx
            .background_executor()
            .spawn(async { droidpilot_updater::check() });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |v, cx| v.checked(result, cx));
        })
        .detach();
    }

    fn checked(&mut self, result: anyhow::Result<Check>, cx: &mut Context<Self>) {
        self.phase = Phase::Idle;
        match result {
            Ok(Check::Available(update)) => {
                self.pending = Some(update);
                self.phase = Phase::Available;
            }
            Ok(Check::NoRelease) => self.toasts.show("当前平台暂无发布版本", cx),
            Ok(Check::Current) => self.toasts.show("已是最新版本", cx),
            Err(e) => self.toasts.show(format!("检查更新失败 · {e}"), cx),
        }
        cx.notify();
    }

    fn install(&mut self, update: Update, cx: &mut Context<Self>) {
        self.phase = Phase::Downloading(0);
        cx.notify();
        let (send, progress) = async_channel::unbounded();
        let job = cx.background_executor().spawn(async move {
            let package = update.download(|percent| {
                let _ = send.try_send(Phase::Downloading(percent));
            })?;
            let _ = send.try_send(Phase::Installing);
            package.install()
        });
        cx.spawn(async move |this, cx| {
            while let Ok(phase) = progress.recv().await {
                let _ = this.update(cx, |v, cx| {
                    v.phase = phase;
                    cx.notify();
                });
            }
            let result = job.await;
            let _ = this.update(cx, |v, cx| match result {
                Ok(()) => cx.defer(crate::tray::quit),
                Err(e) => {
                    v.toasts.show(format!("更新失败 · {e}"), cx);
                    v.phase = Phase::Failed;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
