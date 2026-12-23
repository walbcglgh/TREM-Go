//! 音效播放 —— 對齊 TREM-Tauri 舊版的 `assets/audio/trem_default/*.wav`。
//!
//! 舊版用 `new Audio('./audio/trem_default/{type}.wav').play()`，多個音效可以
//! 重疊播放；更新報音量 0.6，其餘 1.0。
//!
//! rodio 的輸出串流不是 `Send`，所以開一個專屬執行緒持有它，主執行緒只透過
//! channel 送播放指令。沒有音訊裝置時靜靜地不播，不影響其他功能。

use rodio::{Decoder, DeviceSinkBuilder, Source};
use std::io::Cursor;
use std::sync::mpsc::{self, Sender};
use std::thread;

const CWA_WAV: &[u8] = include_bytes!("../assets/audio/trem_default/cwa.wav");
const UPDATE_WAV: &[u8] = include_bytes!("../assets/audio/trem_default/update.wav");
const CANCEL_WAV: &[u8] = include_bytes!("../assets/audio/cancel.wav");
const REPORT_WAV: &[u8] = include_bytes!("../assets/audio/trem_default/report.wav");
// RTS 測站音效 —— 對齊 TREM-Lite `packages/core/static/audio/*.mp3`。
const ALERT_MP3: &[u8] = include_bytes!("../assets/audio/rts/ALERT.mp3");
const INTENSITY_MP3: &[u8] = include_bytes!("../assets/audio/rts/INTENSITY.mp3");
const PGA1_MP3: &[u8] = include_bytes!("../assets/audio/rts/PGA1.mp3");
const PGA2_MP3: &[u8] = include_bytes!("../assets/audio/rts/PGA2.mp3");
const SHINDO0_MP3: &[u8] = include_bytes!("../assets/audio/rts/SHINDO0.mp3");
const SHINDO1_MP3: &[u8] = include_bytes!("../assets/audio/rts/SHINDO1.mp3");
const SHINDO2_MP3: &[u8] = include_bytes!("../assets/audio/rts/SHINDO2.mp3");

/// 可以播放的音效。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clip {
    /// CWA 地震速報（新預警）。
    Cwa,
    /// 緊急地震速報（預警升級為警報）。
    Alert,
    /// 更新報。
    Update,
    /// 取消報。
    Cancel,
    /// 地震報告。
    Report,
    /// 震度速報。
    Intensity,
    /// RTS：PGA 超過 8 gal。
    Pga1,
    /// RTS：PGA 超過 200 gal。
    Pga2,
    /// RTS：震度超過 0 級。
    Shindo0,
    /// RTS：震度超過 1 級。
    Shindo1,
    /// RTS：震度超過 3 級。
    Shindo2,
}

impl Clip {
    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Cwa => CWA_WAV,
            Self::Alert => ALERT_MP3,
            Self::Update => UPDATE_WAV,
            Self::Cancel => CANCEL_WAV,
            Self::Report => REPORT_WAV,
            Self::Intensity => INTENSITY_MP3,
            Self::Pga1 => PGA1_MP3,
            Self::Pga2 => PGA2_MP3,
            Self::Shindo0 => SHINDO0_MP3,
            Self::Shindo1 => SHINDO1_MP3,
            Self::Shindo2 => SHINDO2_MP3,
        }
    }

    /// 對照「設定 → 音效」的個別音效開關（主開關 `audio.enabled` 另外判斷）。
    pub fn allowed(self, audio: &crate::config::AudioConfig) -> bool {
        match self {
            Self::Cwa => audio.sound_eew,
            Self::Alert => audio.sound_eew2,
            Self::Update => audio.sound_update,
            Self::Cancel => audio.sound_update,
            Self::Report => audio.sound_report,
            Self::Intensity => audio.sound_palert,
            Self::Pga1 => audio.sound_pga1,
            Self::Pga2 => audio.sound_pga2,
            Self::Shindo0 => audio.sound_shindo0,
            Self::Shindo1 => audio.sound_shindo1,
            Self::Shindo2 => audio.sound_shindo2,
        }
    }

    /// 舊版 `getAudio`：更新報音量 0.6，其餘 1.0。
    pub fn volume(self) -> f32 {
        match self {
            Self::Update => 0.6,
            _ => 1.0,
        }
    }
}

/// 音效執行緒的把手。
pub struct Audio {
    tx: Sender<Clip>,
}

impl Audio {
    /// 啟動音效執行緒。
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<Clip>();
        let _ = thread::Builder::new()
            .name("trem-audio".into())
            .spawn(move || run(rx));
        Self { tx }
    }

    /// 播放一個音效 —— 不阻塞，可與其他音效重疊。
    pub fn play(&self, clip: Clip) {
        let _ = self.tx.send(clip);
    }
}

fn run(rx: mpsc::Receiver<Clip>) {
    let Ok(sink) = DeviceSinkBuilder::open_default_sink() else {
        // 沒有音訊輸出裝置 —— 把指令收完，不要讓傳送端卡住。
        while rx.recv().is_ok() {}
        return;
    };
    let mixer = sink.mixer().clone();
    while let Ok(clip) = rx.recv() {
        let Ok(decoder) = Decoder::try_from(Cursor::new(clip.bytes())) else {
            continue;
        };
        mixer.add(decoder.amplify(clip.volume()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_clip_decodes() {
        for clip in [
            Clip::Cwa,
            Clip::Alert,
            Clip::Update,
            Clip::Cancel,
            Clip::Report,
            Clip::Intensity,
            Clip::Pga1,
            Clip::Pga2,
            Clip::Shindo0,
            Clip::Shindo1,
            Clip::Shindo2,
        ] {
            assert!(
                Decoder::try_from(Cursor::new(clip.bytes())).is_ok(),
                "{clip:?} 應該要能解碼"
            );
        }
    }

    #[test]
    fn update_plays_quieter() {
        assert_eq!(Clip::Update.volume(), 0.6);
        assert_eq!(Clip::Cwa.volume(), 1.0);
        assert_eq!(Clip::Alert.volume(), 1.0);
        assert_eq!(Clip::Cancel.volume(), 1.0);
        assert_eq!(Clip::Report.volume(), 1.0);
        assert_eq!(Clip::Intensity.volume(), 1.0);
        assert_eq!(Clip::Pga1.volume(), 1.0);
        assert_eq!(Clip::Pga2.volume(), 1.0);
        assert_eq!(Clip::Shindo0.volume(), 1.0);
        assert_eq!(Clip::Shindo1.volume(), 1.0);
        assert_eq!(Clip::Shindo2.volume(), 1.0);
    }
}
