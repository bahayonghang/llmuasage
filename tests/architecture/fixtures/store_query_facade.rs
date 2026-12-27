use crate::{Dashboard as Reader, TopSessionRow, TopSessionsQuery, TopSessionsSort};

fn invalid(reader: &Reader, query: &TopSessionsQuery) -> crate::Result<Vec<TopSessionRow>> {
    reader.ranked_sessions(&TopSessionsQuery {
        sort: TopSessionsSort::Duration,
        ..query.clone()
    })
}
