use std::fmt::Write;

use crate::checklist::{Checklist, Item, Source, Status};

#[derive(Debug, Default, Clone, Copy)]
struct Tally {
    total: u32,
    in_progress: u32,
    done: u32,
}

impl Tally {
    fn of<'a>(items: impl IntoIterator<Item = &'a Item>) -> Self {
        items.into_iter().fold(Self::default(), |mut t, item| {
            t.total += 1;
            match item.status {
                Status::Todo => {}
                Status::InProgress => t.in_progress += 1,
                Status::Done => t.done += 1,
            }
            t
        })
    }

    fn percent(self) -> String {
        if self.total == 0 {
            return "-".into();
        }
        format!(
            "{:.0}%",
            f64::from(self.done) * 100.0 / f64::from(self.total)
        )
    }

    fn fraction(self) -> String {
        format!("{}/{}", self.done, self.total)
    }
}

/// Renders docs/SCOREBOARD.md. Output is deterministic so `--check` can diff it.
pub fn render(list: &Checklist) -> String {
    let parity = Tally::of(list.items().filter(|i| i.source == Source::Parity));
    let extra = Tally::of(list.items().filter(|i| i.source == Source::Extra));

    let mut out = String::new();
    out.push_str("# Mixora scoreboard\n\n");
    out.push_str(
        "Generated from `checklist/features.yaml` by `cargo xtask scoreboard`. Do not edit by hand.\n\n",
    );
    let _ = writeln!(out, "| | Done | In progress | Total | Progress |");
    let _ = writeln!(out, "|---|---:|---:|---:|---:|");
    for (name, t) in [("Parity", parity), ("Beyond parity", extra)] {
        let _ = writeln!(
            out,
            "| {name} | {} | {} | {} | {} |",
            t.done,
            t.in_progress,
            t.total,
            t.percent()
        );
    }

    if !list.checks.is_empty() {
        out.push_str("\n## Production acceptance checks\n\n");
        out.push_str("Follow these in order. A checked box means a passing run has recorded evidence. Feature totals follow the [definition of done](../CONTRIBUTING.md#definition-of-done-for-a-checklist-item). See the [workflow review](production-workflow-review.md) for findings and references.\n");
        let mut phase = None;
        for check in &list.checks {
            let next = list
                .items()
                .find(|item| item.id == check.items[0])
                .expect("validated feature ID")
                .phase
                .as_str();
            if phase != Some(next) {
                let _ = writeln!(out, "\n### {next} · {}\n", list.phases[next]);
                phase = Some(next);
            }
            let mark = if check.evidence.is_some() { "x" } else { " " };
            let _ = writeln!(
                out,
                "- [{mark}] **{} · {}** ({})",
                check.id,
                check.title,
                check.items.join(", ")
            );
            let _ = writeln!(out, "  {}", check.verify.trim().replace('\n', " "));
            if let Some(proof) = &check.evidence {
                let _ = writeln!(out, "  Evidence — {}", proof.trim());
            }
        }
    }

    out.push_str("\n## By phase\n\n| Phase | Goal | Parity | Extras | Progress |\n|---|---|---:|---:|---:|\n");
    for (phase, goal) in &list.phases {
        let in_phase = || list.items().filter(move |i| &i.phase == phase);
        let p = Tally::of(in_phase().filter(|i| i.source == Source::Parity));
        let e = Tally::of(in_phase().filter(|i| i.source == Source::Extra));
        let all = Tally::of(in_phase());
        let _ = writeln!(
            out,
            "| {phase} | {goal} | {} | {} | {} |",
            p.fraction(),
            e.fraction(),
            all.percent()
        );
    }

    out.push_str(
        "\n## By category\n\n| Category | Parity | Extras | Progress |\n|---|---:|---:|---:|\n",
    );
    for category in &list.categories {
        let p = Tally::of(category.items.iter().filter(|i| i.source == Source::Parity));
        let e = Tally::of(category.items.iter().filter(|i| i.source == Source::Extra));
        let all = Tally::of(&category.items);
        let _ = writeln!(
            out,
            "| {} ({}) | {} | {} | {} |",
            category.name,
            category.id,
            p.fraction(),
            e.fraction(),
            all.percent()
        );
    }

    let active: Vec<_> = list
        .items()
        .filter(|i| i.status == Status::InProgress)
        .collect();
    if !active.is_empty() {
        out.push_str("\n## In progress\n\n");
        for item in active {
            let _ = writeln!(out, "- **{}** {} ({})", item.id, item.title, item.phase);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_evidence_is_independent_of_feature_status() {
        let text = "
schema: 1
phases: {P1: Core}
categories:
  - id: SW
    name: Switching
    items:
      - {id: SW-03, title: T-bar, phase: P1, source: parity, status: in-progress}
checks:
  - {id: CANCEL, items: [SW-03], title: Cancel, verify: Cut again}
";
        let mut list = Checklist::parse(text).unwrap();
        assert!(render(&list).contains("- [ ] **CANCEL · Cancel** (SW-03)"));
        list.checks[0].evidence = Some("[Run](run.md)".into());
        let md = render(&list);
        assert!(md.contains("- [x] **CANCEL"));
        assert!(md.contains("[Run](run.md)"));
        assert!(md.contains("| Parity | 0 | 1 | 1 | 0% |"));
    }

    #[test]
    fn counts_parity_and_extras_separately() {
        let list = Checklist::parse(
            "
schema: 1
phases:
  P1: Core
categories:
  - id: IN
    name: Inputs
    items:
      - {id: IN-01, title: A, phase: P1, source: parity, status: done}
      - {id: IN-02, title: B, phase: P1, source: parity, status: todo}
      - {id: IN-03, title: C, phase: P1, source: extra, status: in-progress}
",
        )
        .unwrap();
        let md = render(&list);
        assert!(md.contains("| Parity | 1 | 0 | 2 | 50% |"), "{md}");
        assert!(md.contains("| Beyond parity | 0 | 1 | 1 | 0% |"), "{md}");
        assert!(md.contains("| P1 | Core | 1/2 | 0/1 | 33% |"), "{md}");
        assert!(md.contains("- **IN-03** C (P1)"), "{md}");
    }
}
