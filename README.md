# AI Token Cost Estimator

A Rust CLI that reads one Markdown file or a directory of Markdown files, then reports:

- total word count
- estimated input tokens
- estimated output tokens
- estimated total tokens
- approximate per-model cost in USD
- average estimated cost by provider

## Why "estimated"?

Different providers use different tokenizers. This tool intentionally uses a practical heuristic instead of a provider-specific tokenizer:

- `tokens_from_chars = non_whitespace_chars / 4`
- `tokens_from_words = words * 1.30`
- final estimate = average of both

This is useful for quick planning, budgeting, and rough prompt sizing.

## Features

- accepts a single `.md` file or a directory
- recursively scans directories for `.md` files
- strips most Markdown syntax in `visible` mode
- supports custom pricing JSON
- prints either human-readable output or JSON

## Usage

```bash
cargo run -- ./samples/example.md
cargo run -- ./notes --output-ratio 0.35
cargo run -- ./notes --mode raw --json
cargo run -- ./notes --pricing ./pricing.default.json
```

## CLI options

- `path` - Markdown file or folder
- `--output-ratio` - estimated output tokens as a fraction of input tokens
- `--mode visible|raw` - analyze visible text or raw Markdown
- `--pricing <file>` - load custom model pricing JSON
- `--json` - emit JSON report

## Pricing file format

```json
[
  {
    "provider": "OpenAI",
    "model": "gpt-5.4-mini",
    "input_per_million_usd": 0.75,
    "output_per_million_usd": 4.5,
    "notes": "Official API pricing"
  }
]
```

## Notes

- Built-in pricing is stored in `pricing.default.json`.
- Prices change over time; update the JSON file periodically.
- This project is designed for estimation, not billing reconciliation.
