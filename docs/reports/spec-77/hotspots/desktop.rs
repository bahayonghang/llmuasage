//! Run as an example of the retained desktop crate, never as a GUI or installer.
use std::{env, fs, path::PathBuf};

use llmusage_desktop_lib::{
    FilterDto, SecondaryRequest, TopSessionsDto,
    commands::query::{statistics_summary, top_sessions},
    startup_from_root,
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let root = PathBuf::from(env::args_os().nth(1).expect("sealed workload directory"));
    for profile in ["edge", "main"] {
        let home = tempfile::tempdir()?;
        fs::copy(
            root.join(profile).join("llmusage.db"),
            home.path().join("llmusage.db"),
        )?;
        let state = startup_from_root(Some(home.path().to_owned()))
            .await
            .unwrap();
        let filter = FilterDto {
            timezone: Some("UTC".into()),
            range: Some("all".into()),
            as_of: Some("2026-12-03T12:00:00Z".into()),
            ..FilterDto::default()
        };
        let summary = statistics_summary(
            &state,
            SecondaryRequest {
                request_id: 1,
                filter: filter.clone(),
            },
        )
        .await
        .unwrap();
        let totals = (
            summary.event_count,
            summary.session_count,
            summary.total_tokens,
        );
        let rows = top_sessions(
            &state,
            TopSessionsDto {
                request_id: 2,
                filter,
                sort: "duration".into(),
                limit: Some(10),
                include_pricing: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(rows.len(), 10);
        if profile == "edge" {
            assert_eq!(totals, (96, 63, 3028));
            assert_eq!((summary.cost_usd, summary.priced_records), (Some(0.375), 3));
            assert_eq!(
                (summary.cache_read_tokens, summary.cache_creation_tokens),
                (42, 6)
            );
            assert_eq!(
                (summary.output_tokens, summary.reasoning_output_tokens),
                (34, 10)
            );
            let cross = rows.iter().find(|r| r.session_id == "codex:cross").unwrap();
            assert_eq!(
                (cross.event_count, cross.total_tokens, cross.active_minutes),
                (4, 4, 10)
            );
        } else {
            assert_eq!(totals, (23040, 1440, 528240));
            // Every fixture session spans exactly 16 consecutive minutes.
            for (row, h) in rows.iter().zip([1, 10, 13, 16, 19, 22, 4, 7, 25, 34]) {
                let (day, hour) = (h / 24, h % 24);
                assert_eq!(row.session_id, format!("claude:range-{day}-{hour}"));
                assert_eq!(
                    (row.event_count, row.active_minutes, row.priced_records),
                    (16, 15, Some(0))
                );
                assert_eq!(
                    row.total_tokens as usize,
                    16 * (15 + h % 7 + h % 3 + h % 4 + h % 5 + h % 2)
                );
            }
        }
        println!("{profile} events/sessions/tokens={totals:?}; duration top 10 OK");
        drop(state);
        home.close()?;
    }
    Ok(())
}
