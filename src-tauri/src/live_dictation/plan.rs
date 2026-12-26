//! Which model a session runs, and how it gets to the output language. Pure,
//! so the settings window can show the outcome before anything starts.

use serde::Serialize;
use specta::Type;

use crate::managers::model::{canonical_language_code, supported_code, ModelInfo};
use crate::settings::LiveDictationSettings;

/// Why a session can't start with these settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum PlanError {
    /// No downloaded model does live dictation in the spoken language.
    NoLiveModel,
    /// The chosen model isn't downloaded, or is neither live nor able to
    /// make this translation.
    ModelUnsuitable,
    /// Nothing can produce the output language.
    NoTranslator,
    /// The translating model needs to be told the spoken language.
    PickSpokenLanguage,
}

/// How the output language is reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// Captions are what was said.
    Original,
    /// The speech model translates, on this computer.
    Model { target: String },
    /// Finished sentences go to the post-processing AI provider.
    Provider { target: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub model_id: String,
    pub model_name: String,
    /// The model can't stream: captions appear phrase by phrase.
    pub phrase_mode: bool,
    /// `auto` or a language code as the model spells it.
    pub language: String,
    pub route: Route,
}

/// The language to translate into, if any translation is wanted.
fn target(settings: &LiveDictationSettings) -> Option<&str> {
    let target = settings.output_language.as_deref()?;
    let spoken = settings.language.as_str();
    let same =
        spoken != "auto" && canonical_language_code(spoken) == canonical_language_code(target);
    (!same).then_some(target)
}

fn speaks(model: &ModelInfo, language: &str) -> bool {
    language == "auto"
        || model.supported_languages.is_empty()
        || supported_code(language, &model.supported_languages).is_some()
}

/// The language to run `model` in.
fn model_language(model: &ModelInfo, language: &str) -> String {
    if language != "auto" {
        if let Some(code) = supported_code(language, &model.supported_languages) {
            return code.clone();
        }
    }
    match model.supported_languages.as_slice() {
        [only] => only.clone(),
        [first, ..] if !model.supports_language_detection => first.clone(),
        _ => "auto".to_string(),
    }
}

fn translates(model: &ModelInfo, language: &str, target: &str) -> bool {
    if !model.supports_translation {
        return false;
    }
    let source = match language {
        "auto" => match model.supported_languages.as_slice() {
            [only] => Some(only.as_str()),
            _ => None,
        },
        language => Some(language),
    };
    crate::catalog::translates(&model.id, source, target)
        // A model outside the catalog: Whisper's convention, into English.
        .unwrap_or_else(|| canonical_language_code(target) == "en")
}

/// `models` is in the catalog's order of preference; `dictation_model` is
/// preferred among equals. `has_provider` is whether an AI provider is set up.
pub fn plan(
    models: &[ModelInfo],
    dictation_model: &str,
    settings: &LiveDictationSettings,
    has_provider: bool,
) -> Result<Plan, PlanError> {
    let language = settings.language.as_str();
    let target = target(settings);
    let preferred = || {
        models
            .iter()
            .filter(|m| m.id == dictation_model)
            .chain(models.iter().filter(|m| m.id != dictation_model))
            .filter(|m| m.is_downloaded && speaks(m, language))
    };
    let make = |model: &ModelInfo, route: Route| Plan {
        model_id: model.id.clone(),
        model_name: model.name.clone(),
        phrase_mode: !model.supports_streaming,
        language: model_language(model, language),
        route,
    };
    // What a given model can do for this request.
    let with = |model: &ModelInfo| -> Option<Plan> {
        match target {
            None => model
                .supports_streaming
                .then(|| make(model, Route::Original)),
            Some(target) if translates(model, language, target) => Some(make(
                model,
                Route::Model {
                    target: target.to_string(),
                },
            )),
            Some(target) => (model.supports_streaming && has_provider).then(|| {
                make(
                    model,
                    Route::Provider {
                        target: target.to_string(),
                    },
                )
            }),
        }
    };

    if let Some(id) = &settings.model_id {
        return preferred()
            .find(|m| &m.id == id)
            .and_then(with)
            .ok_or(PlanError::ModelUnsuitable);
    }

    // Captions need a live model. A translation is best made by a speech
    // model on this computer, live if one can, else re-run as the sentence
    // grows; the AI provider is for what no downloaded model covers.
    let live = || preferred().filter(|m| m.supports_streaming);
    let found = match target {
        None => live().find_map(with),
        Some(target) => live()
            .find(|m| translates(m, language, target))
            .or_else(|| {
                let able = || preferred().filter(|m| translates(m, language, target));
                able().find(|m| m.id == dictation_model).or_else(|| {
                    // The best balance of speed and accuracy.
                    able().max_by(|a, b| {
                        (a.speed_score + a.accuracy_score)
                            .total_cmp(&(b.speed_score + b.accuracy_score))
                    })
                })
            })
            .and_then(with)
            .or_else(|| live().find_map(with)),
    };
    if let Some(plan) = found {
        return Ok(plan);
    }
    Err(match target {
        None => PlanError::NoLiveModel,
        Some(target)
            if language == "auto"
                && preferred().any(|m| {
                    m.supported_languages
                        .iter()
                        .any(|source| translates(m, source, target))
                }) =>
        {
            PlanError::PickSpokenLanguage
        }
        Some(_) => PlanError::NoTranslator,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::managers::model::ModelSource;

    fn model(id: &str, streaming: bool, translation: bool, languages: &[&str]) -> ModelInfo {
        ModelInfo {
            id: id.to_string(),
            name: id.to_string(),
            description: String::new(),
            filename: String::new(),
            source: ModelSource::Local,
            size_mb: 0,
            is_downloaded: true,
            is_downloading: false,
            partial_size: 0,
            accuracy_score: 0.0,
            speed_score: 0.0,
            supports_translation: translation,
            is_recommended: false,
            supported_languages: languages.iter().map(|l| l.to_string()).collect(),
            supports_language_selection: true,
            is_custom: false,
            supports_streaming: streaming,
            supports_language_detection: languages.len() > 1,
        }
    }

    fn settings(language: &str, output: Option<&str>) -> LiveDictationSettings {
        LiveDictationSettings {
            language: language.to_string(),
            output_language: output.map(str::to_string),
            ..Default::default()
        }
    }

    fn models() -> Vec<ModelInfo> {
        vec![
            model("batch", false, true, &["en", "de", "fr"]),
            model("live-en", true, false, &["en"]),
            model("live-multi", true, false, &["en-US", "de-DE"]),
        ]
    }

    #[test]
    fn captions_use_a_live_model() {
        let plan = plan(&models(), "batch", &settings("auto", None), false).unwrap();
        assert_eq!(plan.model_id, "live-en");
        assert_eq!(plan.route, Route::Original);
        assert!(!plan.phrase_mode);
    }

    #[test]
    fn the_spoken_language_picks_the_model_and_its_spelling() {
        let plan = plan(&models(), "", &settings("de", None), false).unwrap();
        assert_eq!(plan.model_id, "live-multi");
        assert_eq!(plan.language, "de-DE");
    }

    #[test]
    fn the_same_output_language_is_not_a_translation() {
        let plan = plan(&models(), "", &settings("en", Some("en")), false).unwrap();
        assert_eq!(plan.route, Route::Original);
    }

    #[test]
    fn a_provider_translates_a_live_model() {
        let plan = plan(&models(), "", &settings("de", Some("ja")), true).unwrap();
        assert_eq!(plan.model_id, "live-multi");
        assert_eq!(
            plan.route,
            Route::Provider {
                target: "ja".into()
            }
        );
    }

    #[test]
    fn a_translating_model_is_preferred_to_the_provider() {
        let plan = plan(&models(), "", &settings("de", Some("en")), true).unwrap();
        assert_eq!(plan.model_id, "batch");
        assert_eq!(
            plan.route,
            Route::Model {
                target: "en".into()
            }
        );
    }

    #[test]
    fn without_a_provider_a_translating_model_works_by_phrase() {
        let plan = plan(&models(), "", &settings("de", Some("en")), false).unwrap();
        assert_eq!(plan.model_id, "batch");
        assert!(plan.phrase_mode);
    }

    #[test]
    fn explains_what_is_missing() {
        let none = plan(&models(), "", &settings("ja", None), false);
        assert_eq!(none, Err(PlanError::NoLiveModel));
        let untranslatable = plan(&models(), "", &settings("de", Some("ja")), false);
        assert_eq!(untranslatable, Err(PlanError::NoTranslator));
        let mut chosen = settings("de", None);
        chosen.model_id = Some("live-en".into());
        assert_eq!(
            plan(&models(), "", &chosen, false),
            Err(PlanError::ModelUnsuitable)
        );
    }

    #[test]
    fn catalog_pairs_are_respected() {
        let canary = "handy-computer/canary-180m-flash-gguf/file.gguf";
        assert_eq!(
            crate::catalog::translates(canary, Some("de"), "en"),
            Some(true)
        );
        assert_eq!(
            crate::catalog::translates(canary, Some("de"), "fr"),
            Some(false)
        );
        assert_eq!(crate::catalog::translates(canary, None, "en"), Some(false));
    }
}
