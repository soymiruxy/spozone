use crate::app::AppCommand;
use async_channel::Sender;

#[cfg(target_os = "linux")]
pub struct SpozoneTray {
    cmd_tx: Sender<AppCommand>,
    now_playing: String,
    is_playing: bool,
}

#[cfg(target_os = "linux")]
impl ksni::Tray for SpozoneTray {
    fn id(&self) -> String {
        "dev.spozone.app".into()
    }

    fn icon_name(&self) -> String {
        "dev.spozone.app".into()
    }

    fn title(&self) -> String {
        if self.now_playing.is_empty() {
            "Spozone".into()
        } else {
            format!("Spozone — {}", self.now_playing)
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.cmd_tx.send_blocking(AppCommand::ToggleWindow);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        vec![
            StandardItem {
                label: "Cerrar Spozone".into(),
                icon_name: "application-exit-symbolic".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.cmd_tx.send_blocking(AppCommand::QuitApp);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

#[cfg(target_os = "linux")]
pub async fn spawn_tray(cmd_tx: Sender<AppCommand>) -> Option<ksni::Handle<SpozoneTray>> {
    use ksni::TrayMethods;
    let tray = SpozoneTray {
        cmd_tx,
        now_playing: String::new(),
        is_playing: false,
    };
    tray.spawn().await.ok()
}

#[cfg(target_os = "linux")]
pub async fn update_tray(
    handle: &Option<ksni::Handle<SpozoneTray>>,
    now_playing: String,
    is_playing: bool,
) {
    if let Some(h) = handle {
        h.update(|tray: &mut SpozoneTray| {
            tray.now_playing = now_playing;
            tray.is_playing = is_playing;
        })
        .await;
    }
}

#[cfg(not(target_os = "linux"))]
pub async fn spawn_tray(_cmd_tx: Sender<AppCommand>) -> Option<()> {
    None
}

#[cfg(not(target_os = "linux"))]
pub async fn update_tray(_handle: &Option<()>, _now_playing: String, _is_playing: bool) {}
