use std::path::PathBuf;

use laravel::console::{Console, command};

use crate::words::exam::{self, ConfigFile};

/// Ask the models of a config file about the 40 sentences of the evening, each five times, for at most 5 dollars.
#[command("exam:evening")]
pub async fn evening(
    /// Path to the JSON configuration file.
    config: PathBuf,
    console: &mut Console,
) -> laravel::Result<()> {
    let raw = tokio::fs::read(&config).await?;
    let file: ConfigFile = serde_json::from_slice(&raw)
        .map_err(|error| laravel::Error::msg(format!("The config of the exam has the wrong form: {error}")))?;
    let output_dir = file.output_dir.clone();
    let report = exam::run(&file.resolve()?).await;
    tokio::fs::create_dir_all(&output_dir).await?;
    tokio::fs::write(output_dir.join("report.json"), serde_json::to_vec_pretty(&report)?).await?;

    for model in &report.models {
        let exam::Score {
            runs,
            wrong,
            asked: [asked, has_to_ask],
            straight: [straight, others],
            fast,
            ..
        } = model.score;
        let result = format!(
            "{}: {runs} runs, {wrong} wrong, asked {asked} of {has_to_ask}, straight in {straight} of {others}, {fast} fast",
            model.model_id
        );
        match &model.line {
            Some(line) => {
                console.success(format!("{result}. It passed. Its line for exam/evening/passed.json:"));
                console.line(serde_json::to_string(line)?);
            }
            None => console.warn(format!("{result}. It did not pass.")),
        }
    }
    if report.stopped_by_the_cap {
        console.warn("The exam stopped, because the next call could pass the cap.");
    }
    console.line(format!("The exam cost ${}.", report.cost_usd.normalized()));
    Ok(())
}
