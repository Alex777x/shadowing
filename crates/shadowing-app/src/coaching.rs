use shadowing_core::{Take, UiLanguage};
use shadowing_dsp::ComparisonReport;

/// Which acoustic feedback metric is being explained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricKind {
    Intonation,
    Rhythm,
    Pace,
}

/// Localized explanation, diagnosis, and actionable coaching tip for a score badge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricFeedback {
    pub title: String,
    pub what_it_is: String,
    pub diagnosis: String,
    pub tip: String,
}

/// Build personalized RU/EN coaching feedback for a recorded take's metric.
pub fn build_metric_feedback(
    kind: MetricKind,
    take: &Take,
    comparison: Option<&ComparisonReport>,
    lang: UiLanguage,
) -> MetricFeedback {
    match kind {
        MetricKind::Intonation => intonation_feedback(take.intonation_score, comparison, lang),
        MetricKind::Rhythm => rhythm_feedback(take.rhythm_score, take.pace_ratio, lang),
        MetricKind::Pace => pace_feedback(take.pace_ratio, lang),
    }
}

fn pitch_std(semitones: &[Option<f32>]) -> Option<f32> {
    let vals: Vec<f32> = semitones.iter().flatten().copied().collect();
    if vals.len() < 4 {
        return None;
    }
    let mean = vals.iter().sum::<f32>() / vals.len() as f32;
    let var = vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / vals.len() as f32;
    Some(var.sqrt())
}

fn is_monotone_take(comparison: Option<&ComparisonReport>) -> bool {
    let Some(comp) = comparison else {
        return false;
    };
    let (Some(n_std), Some(u_std)) = (
        pitch_std(&comp.native_pitch.semitones),
        pitch_std(&comp.user_pitch.semitones),
    ) else {
        return false;
    };
    n_std > 1.2 && u_std < n_std * 0.65
}

fn intonation_feedback(
    score: f32,
    comparison: Option<&ComparisonReport>,
    lang: UiLanguage,
) -> MetricFeedback {
    let monotone = is_monotone_take(comparison);
    match lang {
        UiLanguage::Ru => {
            let what_it_is = "Сравнение мелодики речи (подъёмов и спадов тона) в полутонах относительно средней высоты голоса — мужской и женский голоса сравниваются честно. Зелёный: ≥80%, оранжевый: 60–79%, красный: <60%."
                .to_string();
            let (diagnosis, tip) = if score >= 80.0 {
                (
                    format!("Интонация {score:.0}% — отличный результат! Ваш контур почти совпадает с носителем."),
                    "Чтобы закрепить мышечную память, попробуйте повторить фразу ещё раз на 1.0x вслепую (Blind, клавиша B) и сравнить A→B (3)."
                        .to_string(),
                )
            } else if score >= 60.0 {
                let diag = if monotone {
                    format!(
                        "Интонация {score:.0}% (оранжевый): тон звучит заметно ровнее/монотоннее оригинала."
                    )
                } else {
                    format!(
                        "Интонация {score:.0}% (оранжевый): общее направление близко, но часть подъёмов/спадов тона смещена."
                    )
                };
                let tip = if monotone {
                    "Совет: специально слегка преувеличьте «горки» вверх на ударных словах и спад к концу фразы. Включите петлю (L) и сравните синюю и зелёную кривые."
                        .to_string()
                } else {
                    "Совет: включите A→B сравнение (3) и посмотрите на графике, где зелёная линия расходится с синей. Проговорите проблемный участок на 0.85x."
                        .to_string()
                };
                (diag, tip)
            } else {
                let diag = if monotone {
                    format!(
                        "Интонация {score:.0}% (красный): речь звучит слишком ровно по сравнению с выразительным оригиналом."
                    )
                } else {
                    format!(
                        "Интонация {score:.0}% (красный): мелодика и логические ударения сильно отличаются от оригинала."
                    )
                };
                let tip = "Совет: снизьте скорость до 0.75x–0.85x, включите петлю (L) и сначала просто «пропойте» мелодику без акцента на отдельных звуках, глядя на синюю кривую."
                    .to_string();
                (diag, tip)
            };
            MetricFeedback {
                title: format!("Интонация — {score:.0}%"),
                what_it_is,
                diagnosis,
                tip,
            }
        }
        UiLanguage::En => {
            let what_it_is = "Compares pitch melody (rises and falls) in semitones relative to each speaker's median pitch, so male and female voices compare fairly. Green: ≥80%, amber: 60–79%, red: <60%."
                .to_string();
            let (diagnosis, tip) = if score >= 80.0 {
                (
                    format!("Intonation {score:.0}% — great match! Your melody closely follows the speaker."),
                    "Lock it in by repeating once at 1.0x in Blind Mode (B) and checking A→B comparison (3)."
                        .to_string(),
                )
            } else if score >= 60.0 {
                let diag = if monotone {
                    format!(
                        "Intonation {score:.0}% (amber): your delivery sounds flatter/more monotone than the original."
                    )
                } else {
                    format!(
                        "Intonation {score:.0}% (amber): overall contour is close, but some pitch peaks or drops shifted."
                    )
                };
                let tip = if monotone {
                    "Tip: slightly exaggerate the rises on stressed words and the fall at the end. Loop (L) and match the green line to the blue line."
                        .to_string()
                } else {
                    "Tip: press 3 for A→B compare and spot where the green curve diverges from the blue curve, then drill at 0.85x."
                        .to_string()
                };
                (diag, tip)
            } else {
                let diag = if monotone {
                    format!(
                        "Intonation {score:.0}% (red): pitch variation is too flat compared to the speaker."
                    )
                } else {
                    format!(
                        "Intonation {score:.0}% (red): melody and sentence stress differ strongly from the original."
                    )
                };
                let tip = "Tip: slow playback to 0.75x–0.85x, enable Loop (L), and first hum/shadow the rise-and-fall contour before worrying about individual sounds."
                    .to_string();
                (diag, tip)
            };
            MetricFeedback {
                title: format!("Intonation — {score:.0}%"),
                what_it_is,
                diagnosis,
                tip,
            }
        }
        UiLanguage::Es => {
            let what_it_is = "Compara la melodía del tono (subidas y bajadas) en semitonos respecto al tono medio de cada hablante, para comparar voces graves y agudas con justicia. Verde: ≥80%, ámbar: 60–79%, rojo: <60%."
                .to_string();
            let (diagnosis, tip) = if score >= 80.0 {
                (
                    format!("Entonación {score:.0}% — ¡excelente! Tu melodía sigue muy de cerca al hablante."),
                    "Consolídalo repitiendo a 1.0x en modo Blind (B) y revisando la comparación A→B (3)."
                        .to_string(),
                )
            } else if score >= 60.0 {
                let diag = if monotone {
                    format!(
                        "Entonación {score:.0}% (ámbar): tu voz suena más plana/monótona que el original."
                    )
                } else {
                    format!(
                        "Entonación {score:.0}% (ámbar): el contorno general es cercano, pero algunos picos o caídas se desplazaron."
                    )
                };
                let tip = if monotone {
                    "Consejo: exagera ligeramente las subidas en las palabras con énfasis y la caída al final. Activa el bucle (L) y alinea la línea verde con la azul."
                        .to_string()
                } else {
                    "Consejo: pulsa 3 para comparar A→B y detecta dónde se separa la línea verde de la azul. Practica ese tramo a 0.85x."
                        .to_string()
                };
                (diag, tip)
            } else {
                let diag = if monotone {
                    format!(
                        "Entonación {score:.0}% (rojo): la variación tonal es demasiado plana frente al original."
                    )
                } else {
                    format!(
                        "Entonación {score:.0}% (rojo): la melodía y los énfasis difieren bastante del original."
                    )
                };
                let tip = "Consejo: baja la velocidad a 0.75x–0.85x, activa el bucle (L) e imita primero la curva tonal mirando la línea azul."
                    .to_string();
                (diag, tip)
            };
            MetricFeedback {
                title: format!("Entonación — {score:.0}%"),
                what_it_is,
                diagnosis,
                tip,
            }
        }
    }
}

fn rhythm_feedback(score: f32, pace_ratio: f32, lang: UiLanguage) -> MetricFeedback {
    let pct_diff = ((pace_ratio - 1.0).abs() * 100.0).round() as i32;
    match lang {
        UiLanguage::Ru => {
            let what_it_is = "Совпадение акцентов, громкости слогов и пауз между словами (плюс штраф за заметное расхождение в темпе). Зелёный: ≥80%, оранжевый: 60–79%, красный: <60%."
                .to_string();
            let (diagnosis, tip) = if score >= 80.0 {
                (
                    format!("Ритм {score:.0}% — отлично! Расстановка ударений и пауз естественная и синхронная."),
                    "Держите этот темп и попробуйте перейти к более длинной фразе или режиму «Поток»."
                        .to_string(),
                )
            } else if score >= 60.0 {
                let diag = if pace_ratio > 1.20 {
                    format!(
                        "Ритм {score:.0}% (оранжевый): балл снизился в основном из-за того, что вы говорили на {pct_diff}% медленнее оригинала (темп {pace_ratio:.2}x)."
                    )
                } else if pace_ratio < 0.82 {
                    format!(
                        "Ритм {score:.0}% (оранжевый): вы спешили — речь на {pct_diff}% быстрее оригинала (темп {pace_ratio:.2}x), и паузы сжались."
                    )
                } else {
                    format!(
                        "Ритм {score:.0}% (оранжевый): темп близок, но акценты на словах или паузы внутри фразы сместились."
                    )
                };
                let tip = if pace_ratio > 1.20 {
                    "Совет: во время записи (R) идите ровно за красной полоской REC, не делайте лишних пауз между словами и слегка «проглатывайте» безударные артикли/предлоги."
                        .to_string()
                } else if pace_ratio < 0.82 {
                    "Совет: притормозите и ориентируйтесь на красную полоску REC — выделяйте паузы на запятых и тяните ударные гласные чуть дольше."
                        .to_string()
                } else {
                    "Совет: сопоставьте оранжевую волну с синей на графике — ударные слоги должны совпадать по пикам. Прогоните фразу в петле (L) на 0.85x."
                        .to_string()
                };
                (diag, tip)
            } else {
                let diag = if pace_ratio > 1.25 {
                    format!(
                        "Ритм {score:.0}% (красный): заметное отставание от оригинала (медленнее на {pct_diff}%, темп {pace_ratio:.2}x) или длинные паузы внутри фразы."
                    )
                } else if pace_ratio < 0.78 {
                    format!(
                        "Ритм {score:.0}% (красный): слишком быстро (на {pct_diff}% быстрее оригинала) — теряются паузы и ударения."
                    )
                } else {
                    format!(
                        "Ритм {score:.0}% (красный): распределение пауз и ударных слогов сильно отличается от оригинала."
                    )
                };
                let tip = "Совет: сначала прослушайте фразу на 0.85x в петле (L), отстучите ударные слова, затем запишите дубль строго под красную полоску REC."
                    .to_string();
                (diag, tip)
            };
            MetricFeedback {
                title: format!("Ритм — {score:.0}%"),
                what_it_is,
                diagnosis,
                tip,
            }
        }
        UiLanguage::En => {
            let what_it_is = "Measures alignment of stressed syllables, energy peaks, and pauses (with a penalty when overall pace drifts far from the speaker). Green: ≥80%, amber: 60–79%, red: <60%."
                .to_string();
            let (diagnosis, tip) = if score >= 80.0 {
                (
                    format!(
                        "Rhythm {score:.0}% — great! Your stress timing and pauses align naturally."
                    ),
                    "Keep this groove and try a longer phrase or Continuous mode.".to_string(),
                )
            } else if score >= 60.0 {
                let diag = if pace_ratio > 1.20 {
                    format!(
                        "Rhythm {score:.0}% (amber): mainly lowered because you spoke {pct_diff}% slower than the original (pace {pace_ratio:.2}x)."
                    )
                } else if pace_ratio < 0.82 {
                    format!(
                        "Rhythm {score:.0}% (amber): you spoke {pct_diff}% faster than the original (pace {pace_ratio:.2}x), compressing pauses."
                    )
                } else {
                    format!(
                        "Rhythm {score:.0}% (amber): pace is close, but word stress peaks or internal pauses drifted."
                    )
                };
                let tip = if pace_ratio > 1.20 {
                    "Tip: follow the red REC guide bar during recording, trim extra gaps between words, and reduce unstressed articles/prepositions."
                        .to_string()
                } else if pace_ratio < 0.82 {
                    "Tip: slow down to match the red REC guide bar — hold stressed vowels slightly longer and honor comma pauses."
                        .to_string()
                } else {
                    "Tip: compare orange vs blue waveform peaks — stressed syllables should line up. Loop (L) at 0.85x."
                        .to_string()
                };
                (diag, tip)
            } else {
                let diag = if pace_ratio > 1.25 {
                    format!(
                        "Rhythm {score:.0}% (red): strong pace drag ({pct_diff}% slower, {pace_ratio:.2}x) or long internal pauses."
                    )
                } else if pace_ratio < 0.78 {
                    format!(
                        "Rhythm {score:.0}% (red): much faster than original ({pct_diff}% faster), losing pauses and clarity."
                    )
                } else {
                    format!(
                        "Rhythm {score:.0}% (red): pause placement and syllable stress differ strongly from the original."
                    )
                };
                let tip = "Tip: listen at 0.85x on Loop (L), tap out the stressed beats, then record while tracking the red REC guide bar."
                    .to_string();
                (diag, tip)
            };
            MetricFeedback {
                title: format!("Rhythm — {score:.0}%"),
                what_it_is,
                diagnosis,
                tip,
            }
        }
        UiLanguage::Es => {
            let what_it_is = "Mide la alineación de sílabas tónicas, picos de volumen y pausas (con penalización si el tempo se aleja mucho del hablante). Verde: ≥80%, ámbar: 60–79%, rojo: <60%."
                .to_string();
            let (diagnosis, tip) = if score >= 80.0 {
                (
                    format!(
                        "Ritmo {score:.0}% — ¡genial! Tus énfasis y pausas encajan de forma natural."
                    ),
                    "Mantén este ritmo y prueba una frase más larga o el modo Continuo."
                        .to_string(),
                )
            } else if score >= 60.0 {
                let diag = if pace_ratio > 1.20 {
                    format!(
                        "Ritmo {score:.0}% (ámbar): bajó principalmente porque hablaste un {pct_diff}% más lento que el original (tempo {pace_ratio:.2}x)."
                    )
                } else if pace_ratio < 0.82 {
                    format!(
                        "Ritmo {score:.0}% (ámbar): hablaste un {pct_diff}% más rápido que el original (tempo {pace_ratio:.2}x), recortando pausas."
                    )
                } else {
                    format!(
                        "Ritmo {score:.0}% (ámbar): el tempo es cercano, pero los acentos o las pausas internas se desplazaron."
                    )
                };
                let tip = if pace_ratio > 1.20 {
                    "Consejo: sigue la barra roja REC al grabar, reduce pausas extra entre palabras y suaviza artículos/preposiciones átonos."
                        .to_string()
                } else if pace_ratio < 0.82 {
                    "Consejo: frena un poco para seguir la barra roja REC — respeta las pausas de las comas y alarga ligeramente las vocales tónicas."
                        .to_string()
                } else {
                    "Consejo: compara las barras naranjas con las azules — los picos deben coincidir. Usa bucle (L) a 0.85x."
                        .to_string()
                };
                (diag, tip)
            } else {
                let diag = if pace_ratio > 1.25 {
                    format!(
                        "Ritmo {score:.0}% (rojo): retraso marcado ({pct_diff}% más lento, {pace_ratio:.2}x) o pausas internas largas."
                    )
                } else if pace_ratio < 0.78 {
                    format!(
                        "Ritmo {score:.0}% (rojo): demasiado rápido ({pct_diff}% más rápido), perdiendo pausas y claridad."
                    )
                } else {
                    format!(
                        "Ritmo {score:.0}% (rojo): la distribución de pausas y énfasis difiere bastante del original."
                    )
                };
                let tip = "Consejo: escucha a 0.85x en bucle (L), marca los acentos y graba siguiendo la barra roja REC."
                    .to_string();
                (diag, tip)
            };
            MetricFeedback {
                title: format!("Ritmo — {score:.0}%"),
                what_it_is,
                diagnosis,
                tip,
            }
        }
    }
}

fn pace_feedback(pace_ratio: f32, lang: UiLanguage) -> MetricFeedback {
    let pct_diff = ((pace_ratio - 1.0).abs() * 100.0).round() as i32;
    match lang {
        UiLanguage::Ru => {
            let what_it_is = "Отношение длительности вашей речи к длительности оригинала (тишина и щелчки по краям обрезаются). 1.00x = точное совпадение, >1.00x = медленнее, <1.00x = быстрее. Зелёный: 0.85–1.18x, оранжевый: 0.70–1.35x."
                .to_string();
            let (diagnosis, tip) = if (0.85..=1.18).contains(&pace_ratio) {
                (
                    format!("Темп {pace_ratio:.2}x — отлично, скорость речи практически совпадает с носителем!"),
                    "Можно переходить к следующей фразе или тренировать произношение без опоры на текст (Blind, B)."
                        .to_string(),
                )
            } else if pace_ratio > 1.35 {
                (
                    format!("Темп {pace_ratio:.2}x (красный) — вы говорили на {pct_diff}% медленнее оригинала."),
                    "Совет: во время записи (R) следите за красной полоской REC, связывайте соседние слова без пауз. Можно начать с 0.85x и затем вернуться к 1.0x."
                        .to_string(),
                )
            } else if pace_ratio > 1.18 {
                (
                    format!("Темп {pace_ratio:.2}x (оранжевый) — немного медленнее оригинала (на {pct_diff}%)."),
                    "Совет: чуть ускорьте переходы между словами и ориентируйтесь на красную полоску REC во время записи."
                        .to_string(),
                )
            } else if pace_ratio < 0.70 {
                (
                    format!("Темп {pace_ratio:.2}x (красный) — вы говорили на {pct_diff}% быстрее оригинала."),
                    "Совет: вы явно торопитесь — чётче проговаривайте окончания, держите паузы на запятых и следите за красной полоской REC."
                        .to_string(),
                )
            } else {
                (
                    format!("Темп {pace_ratio:.2}x (оранжевый) — немного быстрее оригинала (на {pct_diff}%)."),
                    "Совет: чуть расслабьтесь и потяните ударные гласные, чтобы точнее попасть в ритм носителя."
                        .to_string(),
                )
            };
            MetricFeedback {
                title: format!("Темп — {pace_ratio:.2}x"),
                what_it_is,
                diagnosis,
                tip,
            }
        }
        UiLanguage::En => {
            let what_it_is = "Ratio of your active speaking duration to the native speaker's (edge silence & clicks are trimmed). 1.00x = exact match, >1.00x = slower, <1.00x = faster. Green: 0.85–1.18x, amber: 0.70–1.35x."
                .to_string();
            let (diagnosis, tip) = if (0.85..=1.18).contains(&pace_ratio) {
                (
                    format!(
                        "Pace {pace_ratio:.2}x — great! Your speaking speed closely matches the native speaker."
                    ),
                    "Move on to the next phrase or challenge yourself with Blind Mode (B)."
                        .to_string(),
                )
            } else if pace_ratio > 1.35 {
                (
                    format!("Pace {pace_ratio:.2}x (red) — you spoke {pct_diff}% slower than the original."),
                    "Tip: track the red REC guide bar during recording and link adjacent words smoothly. Build up from 0.85x to 1.0x."
                        .to_string(),
                )
            } else if pace_ratio > 1.18 {
                (
                    format!(
                        "Pace {pace_ratio:.2}x (amber) — slightly slower than the original (by {pct_diff}%)."
                    ),
                    "Tip: tighten transitions between words and follow the red REC guide bar."
                        .to_string(),
                )
            } else if pace_ratio < 0.70 {
                (
                    format!("Pace {pace_ratio:.2}x (red) — you spoke {pct_diff}% faster than the original."),
                    "Tip: slow down, articulate word endings clearly, keep comma pauses, and pace with the red REC guide bar."
                        .to_string(),
                )
            } else {
                (
                    format!(
                        "Pace {pace_ratio:.2}x (amber) — slightly faster than the original (by {pct_diff}%)."
                    ),
                    "Tip: lengthen stressed vowels slightly to lock into the speaker's rhythm."
                        .to_string(),
                )
            };
            MetricFeedback {
                title: format!("Pace — {pace_ratio:.2}x"),
                what_it_is,
                diagnosis,
                tip,
            }
        }
        UiLanguage::Es => {
            let what_it_is = "Relación entre la duración activa de tu voz y la del hablante (silencios y clics iniciales se recortan). 1.00x = coincidencia exacta, >1.00x = más lento, <1.00x = más rápido. Verde: 0.85–1.18x, ámbar: 0.70–1.35x."
                .to_string();
            let (diagnosis, tip) = if (0.85..=1.18).contains(&pace_ratio) {
                (
                    format!(
                        "Tempo {pace_ratio:.2}x — ¡muy bien! Tu velocidad coincide casi exactamente con la del hablante."
                    ),
                    "Pasa a la siguiente frase o ponte a prueba en modo Blind (B).".to_string(),
                )
            } else if pace_ratio > 1.35 {
                (
                    format!("Tempo {pace_ratio:.2}x (rojo) — hablaste un {pct_diff}% más lento que el original."),
                    "Consejo: sigue la barra roja REC al grabar y enlaza palabras seguidas sin pausas. Empieza a 0.85x y sube a 1.0x."
                        .to_string(),
                )
            } else if pace_ratio > 1.18 {
                (
                    format!(
                        "Tempo {pace_ratio:.2}x (ámbar) — ligeramente más lento que el original ({pct_diff}%)."
                    ),
                    "Consejo: acorta las transiciones entre palabras y sigue la barra roja REC."
                        .to_string(),
                )
            } else if pace_ratio < 0.70 {
                (
                    format!("Tempo {pace_ratio:.2}x (rojo) — hablaste un {pct_diff}% más rápido que el original."),
                    "Consejo: baja el ritmo, pronuncia bien las terminaciones, mantén las pausas y sigue la barra roja REC."
                        .to_string(),
                )
            } else {
                (
                    format!("Tempo {pace_ratio:.2}x (ámbar) — ligeramente más rápido que el original ({pct_diff}%)."),
                    "Consejo: alarga un poco las vocales tónicas para encajar con el ritmo del hablante."
                        .to_string(),
                )
            };
            MetricFeedback {
                title: format!("Tempo — {pace_ratio:.2}x"),
                what_it_is,
                diagnosis,
                tip,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use shadowing_dsp::PitchContour;

    fn sample_take(intonation: f32, rhythm: f32, pace: f32) -> Take {
        Take {
            id: 1,
            segment_id: 1,
            audio_path: "take.wav".to_string(),
            duration_ms: 3_000,
            intonation_score: intonation,
            rhythm_score: rhythm,
            pace_ratio: pace,
            whisper_transcript: None,
            created_at: "2026-12-24T13:00:00Z".to_string(),
        }
    }

    #[test]
    fn generates_personalized_ru_and_en_feedback() {
        let take = sample_take(87.0, 64.0, 1.48);

        let int_ru = build_metric_feedback(MetricKind::Intonation, &take, None, UiLanguage::Ru);
        assert!(int_ru.diagnosis.contains("87%"));
        assert!(int_ru.diagnosis.contains("отличный"));

        let rhy_ru = build_metric_feedback(MetricKind::Rhythm, &take, None, UiLanguage::Ru);
        assert!(rhy_ru.diagnosis.contains("48%"));
        assert!(rhy_ru.tip.contains("REC"));

        let pace_en = build_metric_feedback(MetricKind::Pace, &take, None, UiLanguage::En);
        assert!(pace_en.diagnosis.contains("48% slower"));

        let int_es = build_metric_feedback(MetricKind::Intonation, &take, None, UiLanguage::Es);
        assert!(int_es.diagnosis.contains("87%"));
        assert!(int_es.diagnosis.contains("excelente"));
    }

    #[test]
    fn detects_monotone_pitch_spread() {
        let native_pitch = PitchContour {
            frame_ms: 10.0,
            median_hz: Some(120.0),
            raw_hz: Vec::new(),
            semitones: vec![Some(-4.0), Some(0.0), Some(5.0), Some(-3.0), Some(4.0)],
        };
        let flat_pitch = PitchContour {
            frame_ms: 10.0,
            median_hz: Some(120.0),
            raw_hz: Vec::new(),
            semitones: vec![Some(-0.4), Some(0.1), Some(0.5), Some(-0.2), Some(0.3)],
        };
        let comp = ComparisonReport {
            native_waveform: Vec::new(),
            user_waveform: Vec::new(),
            native_pitch,
            user_pitch: flat_pitch,
            native_active_range: (0.0, 1.0),
            intonation_score: 65.0,
            rhythm_score: 75.0,
            pace_ratio: 1.0,
        };
        let take = sample_take(65.0, 75.0, 1.0);
        let fb = build_metric_feedback(MetricKind::Intonation, &take, Some(&comp), UiLanguage::Ru);
        assert!(fb.diagnosis.contains("монотон"));
    }
}
