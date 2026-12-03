use std::path::{Path, PathBuf};

use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::automation::ScoreResult;
use crate::error::Result;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultRecord {
    pub timestamp: String,
    pub score: String,
    pub label: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ResultSaver {
    results_file: PathBuf,
}

impl ResultSaver {
    pub fn new(results_file: impl Into<PathBuf>) -> Self {
        Self {
            results_file: results_file.into(),
        }
    }

    pub fn results_file(&self) -> &Path {
        &self.results_file
    }

    pub fn results_dir(&self) -> &Path {
        self.results_file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    }

    pub fn screenshots_dir(&self) -> PathBuf {
        self.results_dir().join("screenshots")
    }

    pub fn ensure_dirs(&self) -> Result<PathBuf> {
        let dir = self.results_dir();
        std::fs::create_dir_all(dir)?;
        let screenshots = dir.join("screenshots");
        std::fs::create_dir_all(&screenshots)?;
        Ok(dir.to_path_buf())
    }

    pub fn save_score(&self, result: &ScoreResult) -> Result<ResultRecord> {
        self.ensure_dirs()?;

        let mut records = if self.results_file.exists() {
            let contents = std::fs::read_to_string(&self.results_file)?;
            if contents.trim().is_empty() {
                tracing::warn!(
                    "[Persistence] Results file '{}' is empty; initializing new array.",
                    self.results_file.display()
                );
                Vec::new()
            } else {
                match serde_json::from_str::<Vec<ResultRecord>>(&contents) {
                    Ok(existing) => existing,
                    Err(err) => {
                        tracing::warn!(
                            "[Persistence] Results file '{}' is corrupt or non-array ({err}); recovering to [].",
                            self.results_file.display()
                        );
                        Vec::new()
                    }
                }
            }
        } else {
            Vec::new()
        };

        let record = ResultRecord {
            timestamp: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            score: result.score.clone(),
            label: result.label.clone(),
        };
        records.push(record.clone());

        let formatted = serde_json::to_string_pretty(&records)?;
        std::fs::write(&self.results_file, formatted)?;
        tracing::info!(
            "[Persistence] Saved score '{}' to '{}'.",
            record.score,
            self.results_file.display()
        );

        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_filename_resolves_parent_to_dot() {
        let saver = ResultSaver::new("results.json");
        assert_eq!(saver.results_dir(), Path::new("."));
        assert_eq!(saver.screenshots_dir(), Path::new(".").join("screenshots"));
    }

    #[test]
    fn ensure_dirs_and_save_score_appends_pretty_json() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("nested/data/results.json");
        let saver = ResultSaver::new(&file);

        let r1 = saver
            .save_score(&ScoreResult {
                score: "1650".to_string(),
                label: Some("Çok İyi".to_string()),
            })
            .expect("first save");
        assert!(r1.timestamp.ends_with('Z'));
        assert!(dir.path().join("nested/data/screenshots").is_dir());

        let r2 = saver
            .save_score(&ScoreResult {
                score: "1700".to_string(),
                label: None,
            })
            .expect("second save");

        let raw = std::fs::read_to_string(&file).expect("read results.json");
        // Verify 2-space pretty print and explicit null label
        assert!(raw.contains("\n  {\n"));
        assert!(raw.contains("\"label\": null"));

        let parsed: Vec<ResultRecord> = serde_json::from_str(&raw).expect("parse array");
        assert_eq!(parsed, vec![r1, r2]);
    }

    #[test]
    fn recovers_gracefully_from_empty_corrupt_and_non_array_json() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("results.json");
        let saver = ResultSaver::new(&file);

        for invalid_content in ["", "   \n ", "{not valid json", r#"{"score":"1200"}"#] {
            std::fs::write(&file, invalid_content).expect("write invalid seed");
            let rec = saver
                .save_score(&ScoreResult {
                    score: "1555".to_string(),
                    label: Some("İyi".to_string()),
                })
                .expect("recovery save must succeed");

            let raw = std::fs::read_to_string(&file).expect("read recovered file");
            let parsed: Vec<ResultRecord> = serde_json::from_str(&raw).expect("valid array");
            assert_eq!(parsed, vec![rec]);
        }
    }
}
