//! 内置提醒音色：纯 Rust 生成 16-bit PCM WAV，经 Win32 `PlaySoundW` 播放。
//!
//! 不依赖外部音频文件，也不依赖 Windows 声音方案（不同机器上的系统音色可能不同
//! 甚至被静音），保证单文件便携与跨机器听感一致。

const SAMPLE_RATE: u32 = 22050;

/// 音色列表：(稳定 id, 中文名, 英文名)。id 写入 settings.yaml。
pub const SOUND_OPTIONS: &[(&str, &str, &str)] = &[
    ("none", "静音", "Silent"),
    ("chime", "清脆单音", "Crisp Tone"),
    ("dingdong", "双音叮咚", "Two-Tone Chime"),
    ("soft", "柔和三连音", "Soft Arpeggio"),
];

/// 默认音色：静音，保持升级前不打扰的行为。
pub const DEFAULT_SOUND: &str = "none";

pub fn label(id: &str) -> &'static str {
    let zh = crate::i18n::current() == crate::i18n::Lang::ZhCn;
    SOUND_OPTIONS
        .iter()
        .find(|(k, _, _)| *k == id)
        .map(|&(_, zh_l, en_l)| if zh { zh_l } else { en_l })
        .unwrap_or(if zh { "静音" } else { "Silent" })
}

/// 播放指定音色；`none` 或未知 id 不发声。
pub fn play(id: &str) {
    if let Some(wav) = wav_for(id) {
        crate::platform::win32::play_wav_memory(wav);
    }
}

fn wav_for(id: &str) -> Option<Vec<u8>> {
    let tones: &[Tone] = match id {
        "chime" => &[Tone { freq: 880.0, start: 0.0, dur: 0.30, amp: 0.62 }],
        "dingdong" => &[
            Tone { freq: 783.99, start: 0.0, dur: 0.22, amp: 0.58 },
            Tone { freq: 1046.50, start: 0.18, dur: 0.38, amp: 0.62 },
        ],
        "soft" => &[
            Tone { freq: 523.25, start: 0.0, dur: 0.26, amp: 0.48 },
            Tone { freq: 659.25, start: 0.14, dur: 0.26, amp: 0.48 },
            Tone { freq: 783.99, start: 0.28, dur: 0.40, amp: 0.52 },
        ],
        _ => return None,
    };
    Some(synthesize_wav(tones))
}

#[derive(Clone, Copy)]
struct Tone {
    freq: f64,
    start: f64,
    dur: f64,
    amp: f64,
}

/// 生成单声道 16-bit PCM WAV；带 5ms 起音与指数衰减，避免爆音。
fn synthesize_wav(tones: &[Tone]) -> Vec<u8> {
    let total = tones.iter().map(|t| t.start + t.dur).fold(0.0_f64, f64::max);
    let n = (total * SAMPLE_RATE as f64).ceil() as usize;
    let mut pcm = Vec::with_capacity(n * 2);
    for i in 0..n {
        let t = i as f64 / SAMPLE_RATE as f64;
        let mut v = 0.0_f64;
        for tone in tones {
            let u = t - tone.start;
            if u < 0.0 || u >= tone.dur {
                continue;
            }
            let attack = (u / 0.005).min(1.0);
            let fade_out = ((tone.dur - u) / 0.025).min(1.0);
            let decay = (-4.0 * u / tone.dur).exp();
            v += tone.amp * attack * fade_out * decay
                * (2.0 * std::f64::consts::PI * tone.freq * u).sin();
        }
        let s = (v.clamp(-1.0, 1.0) * 32767.0) as i16;
        pcm.extend_from_slice(&s.to_le_bytes());
    }
    let data_len = pcm.len() as u32;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(&pcm);
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn none_returns_no_wav() {
        assert!(wav_for("none").is_none());
        assert!(wav_for("unknown").is_none());
    }

    #[test]
    fn every_sound_is_valid_pcm_wav() {
        for &(id, _, _) in SOUND_OPTIONS.iter().filter(|(id, _, _)| *id != "none") {
            let wav = wav_for(id).expect("sound should synthesize");
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            assert_eq!(&wav[36..40], b"data");
            let data_len = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
            assert_eq!(wav.len(), 44 + data_len);
            assert!(data_len > 4000, "sound too short: {id}");
            let samples: Vec<i16> = wav[44..]
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]))
                .collect();
            assert!(samples.iter().any(|&s| s > 1000), "sound silent: {id}");
            assert!(samples.iter().any(|&s| s < -1000), "sound unbalanced: {id}");
        }
    }
}
