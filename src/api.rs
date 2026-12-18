use crate::artifacts::{Artifact, Source};
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::time::Duration;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckRequest {
    pub os: &'static str,
    pub os_version: String,
    pub artifacts: Vec<Artifact>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recommendation {
    pub name: String,
    pub id: String,
    /// The installed version.
    pub version: String,
    pub recommended_version: Option<String>,
    /// Nothing if the app is up to date.
    #[serde(rename = "type")]
    pub kind: Option<RecommendationType>,
    pub source: Source,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "UPPERCASE")]
pub enum RecommendationType {
    Update,
    Untracked,
    /// A type added to the API after this version of the CLI was released.
    #[serde(other)]
    Other,
}

/// Asks the API which apps have updates.
pub fn check(url: &str, request: &CheckRequest) -> Result<Vec<Recommendation>, Box<dyn Error>> {
    let response = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?
        .post(format!("{}/check", url.trim_end_matches('/')))
        .json(request)
        .send()?;

    let status = response.status();
    if !status.is_success() {
        // The API explains what was wrong with the request in the body.
        let reason = response.text().unwrap_or_default();
        return Err(format!("the API returned {status}: {reason}")
            .trim_end_matches([':', ' '])
            .into());
    }

    Ok(response.json()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_recommendation_types_are_accepted() {
        let parse = |json| serde_json::from_str::<Option<RecommendationType>>(json).unwrap();

        assert_eq!(parse("null"), None);
        assert_eq!(parse(r#""UPDATE""#), Some(RecommendationType::Update));
        assert_eq!(parse(r#""UNTRACKED""#), Some(RecommendationType::Untracked));
        assert_eq!(parse(r#""SOMETHING_NEW""#), Some(RecommendationType::Other));
    }
}
