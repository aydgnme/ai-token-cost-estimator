use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use clap::{Parser, ValueEnum};
use regex::Regex;
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

const DEFAULT_PRICING_JSON: &str = include_str!("../pricing.default.json");

#[derive(Parser, Debug)]
#[command(
    name = "ai-token-cost-estimator",
    version,
    about = "Reads Markdown files and estimates word count, token usage, and approximate AI API costs."
)]
struct Cli {
    /// Path to a Markdown file or a directory containing .md files
    path: PathBuf,

    /// Estimated output tokens = input_tokens * output_ratio
    #[arg(long, default_value_t = 0.25)]
    output_ratio: f64,

    /// How content should be analyzed
    #[arg(long, value_enum, default_value_t = ContentMode::Visible)]
    mode: ContentMode,

    /// Optional JSON pricing file path. Falls back to built-in pricing if omitted.
    #[arg(long)]
    pricing: Option<PathBuf>,

    /// Output full machine-readable JSON
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum, Serialize)]
#[serde(rename_all = "snake_case")]
enum ContentMode {
    Raw,
    Visible,
}

#[derive(Debug, Clone, Serialize)]
struct FileAnalysis {
    path: String,
    characters: usize,
    non_whitespace_characters: usize,
    words: usize,
    estimated_input_tokens: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ModelPricing {
    provider: String,
    model: String,
    input_per_million_usd: f64,
    output_per_million_usd: f64,
    notes: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct ModelCost {
    provider: String,
    model: String,
    input_per_million_usd: f64,
    output_per_million_usd: f64,
    estimated_input_cost_usd: f64,
    estimated_output_cost_usd: f64,
    estimated_total_cost_usd: f64,
}

#[derive(Debug, Clone, Serialize)]
struct ProviderAverage {
    provider: String,
    model_count: usize,
    average_total_cost_usd: f64,
}

#[derive(Debug, Clone, Serialize)]
struct Summary {
    file_count: usize,
    total_characters: usize,
    total_non_whitespace_characters: usize,
    total_words: usize,
    estimated_input_tokens: usize,
    estimated_output_tokens: usize,
    estimated_total_tokens: usize,
    output_ratio: f64,
    mode: ContentMode,
}

#[derive(Debug, Clone, Serialize)]
struct AnalysisReport {
    summary: Summary,
    files: Vec<FileAnalysis>,
    model_costs: Vec<ModelCost>,
    provider_averages: Vec<ProviderAverage>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    if cli.output_ratio < 0.0 {
        return Err(anyhow!("--output-ratio must be >= 0"));
    }

    let pricing = load_pricing(cli.pricing.as_deref())?;
    let markdown_files = collect_markdown_files(&cli.path)?;

    if markdown_files.is_empty() {
        return Err(anyhow!(
            "No Markdown files were found at {}",
            cli.path.display()
        ));
    }

    let mut file_analyses = Vec::new();

    for file in &markdown_files {
        let raw = fs::read_to_string(file)
            .with_context(|| format!("Failed to read {}", file.display()))?;

        let content = match cli.mode {
            ContentMode::Raw => raw,
            ContentMode::Visible => normalize_visible_markdown(&raw),
        };

        file_analyses.push(analyze_content(file, &content)?);
    }

    let summary = summarize(&file_analyses, cli.output_ratio, cli.mode);
    let model_costs = calculate_model_costs(
        &pricing,
        summary.estimated_input_tokens,
        summary.estimated_output_tokens,
    );
    let provider_averages = calculate_provider_averages(&model_costs);

    let report = AnalysisReport {
        summary,
        files: file_analyses,
        model_costs,
        provider_averages,
    };

    if cli.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_report(&report);
    }

    Ok(())
}

fn load_pricing(path: Option<&Path>) -> Result<Vec<ModelPricing>> {
    let data = match path {
        Some(path) => fs::read_to_string(path)
            .with_context(|| format!("Failed to read pricing file {}", path.display()))?,
        None => DEFAULT_PRICING_JSON.to_owned(),
    };

    let models: Vec<ModelPricing> =
        serde_json::from_str(&data).context("Failed to parse pricing JSON")?;

    if models.is_empty() {
        return Err(anyhow!("Pricing file does not contain any models"));
    }

    Ok(models)
}

fn collect_markdown_files(path: &Path) -> Result<Vec<PathBuf>> {
    if path.is_file() {
        if is_markdown_file(path) {
            return Ok(vec![path.to_path_buf()]);
        }

        return Err(anyhow!(
            "Expected a .md file, but got {}",
            path.display()
        ));
    }

    if !path.exists() {
        return Err(anyhow!("Path does not exist: {}", path.display()));
    }

    let mut files = WalkDir::new(path)
        .into_iter()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.into_path())
        .filter(|entry| is_markdown_file(entry))
        .collect::<Vec<_>>();

    files.sort();

    Ok(files)
}

fn is_markdown_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("md"))
        .unwrap_or(false)
}

fn analyze_content(path: &Path, content: &str) -> Result<FileAnalysis> {
    let words_re = Regex::new(r"(?u)[\p{L}\p{N}]+(?:['’-][\p{L}\p{N}]+)*")?;
    let words = words_re.find_iter(content).count();
    let characters = content.chars().count();
    let non_whitespace_characters = content.chars().filter(|c| !c.is_whitespace()).count();
    let estimated_input_tokens = estimate_tokens(words, non_whitespace_characters);

    Ok(FileAnalysis {
        path: path.display().to_string(),
        characters,
        non_whitespace_characters,
        words,
        estimated_input_tokens,
    })
}

fn estimate_tokens(words: usize, non_whitespace_characters: usize) -> usize {
    let by_chars = non_whitespace_characters as f64 / 4.0;
    let by_words = words as f64 * 1.30;

    ((by_chars + by_words) / 2.0).round().max(1.0) as usize
}

fn summarize(files: &[FileAnalysis], output_ratio: f64, mode: ContentMode) -> Summary {
    let total_characters = files.iter().map(|f| f.characters).sum::<usize>();
    let total_non_whitespace_characters = files
        .iter()
        .map(|f| f.non_whitespace_characters)
        .sum::<usize>();
    let total_words = files.iter().map(|f| f.words).sum::<usize>();
    let estimated_input_tokens = files
        .iter()
        .map(|f| f.estimated_input_tokens)
        .sum::<usize>();
    let estimated_output_tokens =
        ((estimated_input_tokens as f64) * output_ratio).round().max(0.0) as usize;

    Summary {
        file_count: files.len(),
        total_characters,
        total_non_whitespace_characters,
        total_words,
        estimated_input_tokens,
        estimated_output_tokens,
        estimated_total_tokens: estimated_input_tokens + estimated_output_tokens,
        output_ratio,
        mode,
    }
}

fn calculate_model_costs(
    pricing: &[ModelPricing],
    input_tokens: usize,
    output_tokens: usize,
) -> Vec<ModelCost> {
    let input_million = input_tokens as f64 / 1_000_000.0;
    let output_million = output_tokens as f64 / 1_000_000.0;

    let mut rows = pricing
        .iter()
        .map(|model| {
            let input_cost = input_million * model.input_per_million_usd;
            let output_cost = output_million * model.output_per_million_usd;

            ModelCost {
                provider: model.provider.clone(),
                model: model.model.clone(),
                input_per_million_usd: model.input_per_million_usd,
                output_per_million_usd: model.output_per_million_usd,
                estimated_input_cost_usd: input_cost,
                estimated_output_cost_usd: output_cost,
                estimated_total_cost_usd: input_cost + output_cost,
            }
        })
        .collect::<Vec<_>>();

    rows.sort_by(|a, b| {
        a.provider
            .cmp(&b.provider)
            .then_with(|| a.estimated_total_cost_usd.total_cmp(&b.estimated_total_cost_usd))
    });

    rows
}

fn calculate_provider_averages(model_costs: &[ModelCost]) -> Vec<ProviderAverage> {
    let mut grouped: BTreeMap<String, Vec<&ModelCost>> = BTreeMap::new();

    for row in model_costs {
        grouped.entry(row.provider.clone()).or_default().push(row);
    }

    grouped
        .into_iter()
        .map(|(provider, rows)| {
            let total = rows.iter().map(|row| row.estimated_total_cost_usd).sum::<f64>();
            let model_count = rows.len();

            ProviderAverage {
                provider,
                model_count,
                average_total_cost_usd: if model_count == 0 {
                    0.0
                } else {
                    total / model_count as f64
                },
            }
        })
        .collect()
}

fn normalize_visible_markdown(raw: &str) -> String {
    let mut text = raw.replace("\r\n", "\n");

    let front_matter_re = Regex::new(r"(?s)\A---\n.*?\n---\n").expect("valid regex");
    text = front_matter_re.replace(&text, " ").into_owned();

    let html_comment_re = Regex::new(r"(?s)<!--.*?-->").expect("valid regex");
    text = html_comment_re.replace_all(&text, " ").into_owned();

    let fenced_code_re = Regex::new(r"(?s)```.*?```").expect("valid regex");
    text = fenced_code_re.replace_all(&text, " ").into_owned();

    let image_re = Regex::new(r"!\[([^\]]*)\]\([^)]+\)").expect("valid regex");
    text = image_re.replace_all(&text, "$1").into_owned();

    let link_re = Regex::new(r"\[([^\]]+)\]\([^)]+\)").expect("valid regex");
    text = link_re.replace_all(&text, "$1").into_owned();

    let inline_code_re = Regex::new(r"`([^`]*)`").expect("valid regex");
    text = inline_code_re.replace_all(&text, "$1").into_owned();

    let html_tag_re = Regex::new(r"(?s)<[^>]+>").expect("valid regex");
    text = html_tag_re.replace_all(&text, " ").into_owned();

    let prefix_re =
        Regex::new(r"(?m)^\s{0,3}(#{1,6}\s+|>+\s*|\- \s*|\* \s*|\+ \s*|\d+\.\s+)").expect("valid regex");
    text = prefix_re.replace_all(&text, "").into_owned();

    text = text.replace('|', " ");
    text = text.replace('*', " ");
    text = text.replace('_', " ");
    text = text.replace('~', " ");

    let whitespace_re = Regex::new(r"\s+").expect("valid regex");
    whitespace_re.replace_all(text.trim(), " ").into_owned()
}

fn print_report(report: &AnalysisReport) {
    println!("AI Token & Cost Estimator");
    println!("=========================\n");

    println!("Summary");
    println!("-------");
    println!("Files scanned           : {}", report.summary.file_count);
    println!("Mode                    : {:?}", report.summary.mode);
    println!("Characters              : {}", report.summary.total_characters);
    println!(
        "Non-whitespace chars    : {}",
        report.summary.total_non_whitespace_characters
    );
    println!("Words                   : {}", report.summary.total_words);
    println!(
        "Estimated input tokens  : {}",
        report.summary.estimated_input_tokens
    );
    println!(
        "Estimated output tokens : {}",
        report.summary.estimated_output_tokens
    );
    println!(
        "Estimated total tokens  : {}",
        report.summary.estimated_total_tokens
    );
    println!("Output ratio            : {:.2}", report.summary.output_ratio);
    println!();

    println!("Per-file breakdown");
    println!("------------------");
    for file in &report.files {
        println!(
            "- {} | words: {} | est. input tokens: {}",
            file.path, file.words, file.estimated_input_tokens
        );
    }
    println!();

    println!("Estimated model costs (USD)");
    println!("---------------------------");
    println!(
        "{:<12} {:<28} {:>10} {:>10} {:>12}",
        "Provider", "Model", "Input $/1M", "Output $/1M", "Est. Total"
    );
    for row in &report.model_costs {
        println!(
            "{:<12} {:<28} {:>10.3} {:>10.3} {:>12.6}",
            row.provider,
            row.model,
            row.input_per_million_usd,
            row.output_per_million_usd,
            row.estimated_total_cost_usd
        );
    }
    println!();

    println!("Average estimated cost by provider (USD)");
    println!("----------------------------------------");
    for provider in &report.provider_averages {
        println!(
            "- {} ({} models): {:.6}",
            provider.provider, provider.model_count, provider.average_total_cost_usd
        );
    }

    println!();
    println!("Note: token counts are estimates, not tokenizer-exact values.");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_basic_markdown() {
        let input = r#"
---
title: Demo
---

# Heading

This is [a link](https://example.com) and `inline code`.

```rust
fn main() {}
```

- item one
- item two
"#;

        let out = normalize_visible_markdown(input);
        assert!(out.contains("Heading"));
        assert!(out.contains("This is a link and inline code."));
        assert!(!out.contains("fn main"));
    }

    #[test]
    fn estimates_tokens_positive() {
        let tokens = estimate_tokens(100, 500);
        assert!(tokens > 0);
    }
}
