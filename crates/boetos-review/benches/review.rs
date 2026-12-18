use std::{fmt::Write as _, hint::black_box};

use boetos_review::{
    Language, PreparationConfig, ValidationConfig, ValidationOutcome, prepare_diff,
    validate_response,
};
use criterion::{Criterion, Throughput, criterion_group, criterion_main};

fn prepare_large_diff(criterion: &mut Criterion) {
    let mut patch = String::new();
    for index in 0..240 {
        let path = format!("catalog/section-{index}.txt");
        writeln!(
            patch,
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,40 +1,40 @@"
        )
        .unwrap();
        for row in 0..40 {
            writeln!(patch, "-Previous wording for row {row} in this section.").unwrap();
            writeln!(patch, "+Updated wording for row {row} in this section.").unwrap();
        }
    }
    let config = PreparationConfig::default();
    assert!(prepare_diff(&patch, &config).unwrap().is_divided());
    let mut group = criterion.benchmark_group("preparation");
    group.throughput(Throughput::Bytes(patch.len() as u64));
    group.bench_function("240_files", |bench| {
        bench.iter(|| prepare_diff(black_box(&patch), black_box(&config)).unwrap());
    });
    group.finish();
}

fn validate_recorded_response(criterion: &mut Criterion) {
    let patch = include_str!("../evals/cases/06-filtered-artifacts/diff.patch");
    let recording: serde_json::Value = serde_json::from_str(include_str!(
        "../evals/recordings/handwritten-v1/06-filtered-artifacts.json"
    ))
    .unwrap();
    let raw = recording["groups"][0]["first"].to_string();
    let prepared = prepare_diff(patch, &PreparationConfig::default()).unwrap();
    let scope = prepared.groups()[0].scope();
    let config = ValidationConfig::new(Language::English);
    assert!(matches!(
        validate_response(&raw, scope, &config),
        ValidationOutcome::Valid(_)
    ));

    criterion.bench_function("validation/recorded_response", |bench| {
        bench.iter(|| validate_response(black_box(&raw), black_box(scope), black_box(&config)));
    });
}

criterion_group!(benches, prepare_large_diff, validate_recorded_response);
criterion_main!(benches);
