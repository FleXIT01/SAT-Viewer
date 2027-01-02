//! Converts finished recordings to MP4, one after the other.

use sat_core::error::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub file: String,
    pub keep_original: bool,
}

/// The waiting conversions. They are saved, so that the next start goes on.
pub struct Queue {
    path: PathBuf,
    jobs: Mutex<Vec<Job>>,
    /// Progress of the first job in percent.
    percent: Mutex<u8>,
    problem: Mutex<Option<String>>,
}

impl Queue {
    pub fn load(path: PathBuf) -> Self {
        let jobs = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Queue {
            path,
            jobs: Mutex::new(jobs),
            percent: Mutex::new(0),
            problem: Mutex::new(None),
        }
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Job>)) -> Result<()> {
        let mut jobs = self.jobs.lock().unwrap();
        change(&mut jobs);
        if let Some(directory) = self.path.parent() {
            std::fs::create_dir_all(directory)?;
        }
        std::fs::write(&self.path, serde_json::to_string(&*jobs)?)?;
        Ok(())
    }

    pub fn add(&self, job: Job) -> Result<()> {
        *self.problem.lock().unwrap() = None;
        self.change(|jobs| {
            if !jobs.iter().any(|other| other.file == job.file) {
                jobs.push(job);
            }
        })
    }

    pub fn first(&self) -> Option<Job> {
        self.jobs.lock().unwrap().first().cloned()
    }

    pub fn contains(&self, file: &str) -> bool {
        self.jobs.lock().unwrap().iter().any(|job| job.file == file)
    }

    pub fn set_percent(&self, percent: u8) {
        *self.percent.lock().unwrap() = percent;
    }

    /// Takes a finished job from the list.
    pub fn finish(&self, file: &str, problem: Option<String>) -> Result<()> {
        *self.problem.lock().unwrap() = problem;
        self.set_percent(0);
        self.change(|jobs| jobs.retain(|job| job.file != file))
    }

    pub fn problem(&self) -> Option<String> {
        self.problem.lock().unwrap().clone()
    }

    /// Progress of a file, or `None` if it is not waiting.
    pub fn progress(&self, file: &str) -> Option<u8> {
        let jobs = self.jobs.lock().unwrap();
        match jobs.iter().position(|job| job.file == file)? {
            0 => Some(*self.percent.lock().unwrap()),
            _ => Some(0),
        }
    }
}

pub fn target(source: &Path) -> PathBuf {
    source.with_extension("mp4")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_jobs_survive_a_restart() {
        let path =
            std::env::temp_dir().join(format!("satviewer-conversions-{}.json", std::process::id()));
        let job = |file: &str| Job {
            file: file.into(),
            keep_original: false,
        };
        let queue = Queue::load(path.clone());
        queue.add(job("a.ts")).unwrap();
        queue.add(job("b.ts")).unwrap();
        queue.add(job("a.ts")).unwrap();
        queue.set_percent(40);
        assert_eq!(queue.progress("a.ts"), Some(40));
        assert_eq!(queue.progress("b.ts"), Some(0));
        queue.finish("a.ts", Some("voll".into())).unwrap();
        assert_eq!(queue.problem().as_deref(), Some("voll"));

        let queue = Queue::load(path.clone());
        assert_eq!(queue.first(), Some(job("b.ts")));
        assert!(!queue.contains("a.ts"));
        std::fs::remove_file(path).ok();
    }
}
