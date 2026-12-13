//! Bounded local selection metadata. Never copies message text or writes state.

use zeroize::Zeroizing;

pub const PAGE_ROWS: usize = 6;
pub const SEARCH_BYTES: usize = 64;
/// View-owned literal query. Private text is never retained in list metadata.
#[derive(Default)]
pub struct Search(Zeroizing<String>);
impl Search {
    pub fn parse(bytes: &[u8]) -> Result<Self, ()> {
        let text = std::str::from_utf8(bytes).map_err(|_| ())?;
        if bytes.len() > SEARCH_BYTES
            || text.chars().any(|c| {
                c.is_control()
                    || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                        | '\u{200e}' | '\u{200f}' | '\u{61c}' | '\u{2028}' | '\u{2029}')
            })
        {
            return Err(());
        }
        Ok(Self(Zeroizing::new(text.to_owned())))
    }
    pub fn active(&self) -> bool {
        !self.0.is_empty()
    }
    pub fn matches(&self, account: &str, subject: &str, body: &str) -> bool {
        [account, subject, body]
            .iter()
            .any(|field| field.contains(self.0.as_str()))
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Unread,
    Read,
    Unknown,
    Pending,
    Retired,
}
impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unread => "UNREAD",
            Self::Read => "READ",
            Self::Unknown => "UNKNOWN",
            Self::Pending => "PENDING",
            Self::Retired => "RETIRED",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry {
    pub index: usize,
    pub status: Status,
}
/// Find only unread metadata strictly beyond the current displayed position.
/// Missing selections and directions without a candidate keep their position.
pub(super) fn unread_position(entries: &[Entry], position: usize, forward: bool) -> usize {
    if entries.get(position).is_none() {
        return position;
    }
    let unread = |&candidate: &usize| entries[candidate].status == Status::Unread;
    if forward {
        (position + 1..entries.len()).find(unread)
    } else {
        (0..position).rev().find(unread)
    }
    .unwrap_or(position)
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Filter {
    All,
    Unread,
    Sent,
}
pub struct Inbox {
    all: Vec<Entry>,
    shown: Vec<Entry>,
    position: usize,
    filter: Filter,
    matching: Option<Vec<usize>>,
}
impl Inbox {
    pub fn new(entries: Vec<Entry>) -> Self {
        let mut model = Self {
            all: Vec::new(),
            shown: Vec::new(),
            position: 0,
            filter: Filter::All,
            matching: None,
        };
        model.refresh(entries);
        model
    }
    pub fn refresh(&mut self, entries: Vec<Entry>) {
        assert!(entries.len() <= 64);
        let selected = self.selected().map(|e| e.index);
        self.all = entries;
        self.rebuild();
        self.position = selected
            .and_then(|index| self.shown.iter().position(|e| e.index == index))
            .unwrap_or(self.position)
            .min(self.shown.len().saturating_sub(1));
    }
    pub fn filter(&mut self, filter: Filter) -> bool {
        if filter == Filter::Unread && self.all.iter().any(|e| e.status == Status::Unknown) {
            return false;
        }
        self.filter = filter;
        self.position = 0;
        self.rebuild();
        true
    }
    pub fn search(&mut self, matching: Option<Vec<usize>>) {
        self.matching = matching;
        self.position = 0;
        self.rebuild();
    }
    pub fn refresh_matching(&mut self, entries: Vec<Entry>, matching: Option<Vec<usize>>) {
        self.matching = matching;
        self.refresh(entries);
    }
    fn rebuild(&mut self) {
        // Keep all scoped statuses, including unknowns hidden by a query.
        self.shown = self
            .all
            .iter()
            .rev()
            .copied()
            .filter(|e| {
                (match self.filter {
                    Filter::All => true,
                    Filter::Unread => e.status == Status::Unread,
                    Filter::Sent => matches!(e.status, Status::Pending | Status::Retired),
                }) && self
                    .matching
                    .as_ref()
                    .is_none_or(|indices| indices.contains(&e.index))
            })
            .collect();
    }
    pub fn mode(&self) -> Filter {
        self.filter
    }
    pub fn selected(&self) -> Option<Entry> {
        self.shown.get(self.position).copied()
    }
    pub fn position(&self) -> usize {
        self.position
    }
    pub fn eligible(&self) -> &[Entry] {
        &self.shown
    }
    pub fn select_index(&mut self, index: usize) {
        if let Some(position) = self.shown.iter().position(|e| e.index == index) {
            self.position = position;
        }
    }
    pub fn len(&self) -> usize {
        self.shown.len()
    }
    pub fn visible(&self) -> &[Entry] {
        let start = self.position / PAGE_ROWS * PAGE_ROWS;
        &self.shown[start..self.shown.len().min(start + PAGE_ROWS)]
    }
    pub fn page(&self) -> (usize, usize) {
        if self.shown.is_empty() {
            (0, 0)
        } else {
            (
                self.position / PAGE_ROWS + 1,
                self.shown.len().div_ceil(PAGE_ROWS),
            )
        }
    }
    pub fn unread(&mut self, forward: bool) {
        self.position = unread_position(&self.shown, self.position, forward);
    }
    pub fn first(&mut self) {
        self.position = 0;
    }
    pub fn last(&mut self) {
        self.position = self.shown.len().saturating_sub(1);
    }
    pub fn up(&mut self) {
        self.position = self.position.saturating_sub(1);
    }
    pub fn down(&mut self) {
        self.position = (self.position + 1).min(self.shown.len().saturating_sub(1));
    }
    pub fn next(&mut self) {
        let start = (self.position / PAGE_ROWS + 1) * PAGE_ROWS;
        if start < self.shown.len() {
            self.position = start;
        }
    }
    pub fn previous(&mut self) {
        let page = self.position / PAGE_ROWS;
        if page > 0 {
            self.position = (page - 1) * PAGE_ROWS;
        }
    }
}
/// Original indices of the newest retained record for each exact stored peer.
/// Account/device strings stay borrowed while deriving this body-free metadata.
pub struct Correspondents {
    groups: Vec<usize>,
    unread: Vec<Option<usize>>,
    position: usize,
}
impl Correspondents {
    pub fn new(peers: &[(&str, u32)]) -> Self {
        let mut model = Self {
            groups: Vec::new(),
            unread: Vec::new(),
            position: 0,
        };
        model.refresh(peers);
        model
    }
    pub fn refresh(&mut self, peers: &[(&str, u32)]) {
        assert!(peers.len() <= 64);
        let selected = self.selected();
        self.groups = (0..peers.len())
            .rev()
            .filter(|&index| !peers[index + 1..].contains(&peers[index]))
            .collect();
        self.unread = vec![None; peers.len()];
        self.position = selected
            .and_then(|index| {
                self.groups
                    .iter()
                    .position(|&candidate| peers.get(candidate) == peers.get(index))
            })
            .unwrap_or(self.position)
            .min(self.groups.len().saturating_sub(1));
    }
    /// Entire retained groups, independent of any inbox filter or private query.
    pub fn refresh_counts(&mut self, peers: &[(&str, u32)], entries: &[Entry], tracked: bool) {
        self.refresh(peers);
        assert!(entries.len() <= 64);
        if tracked {
            for &group in &self.groups {
                self.unread[group] = Some(
                    entries
                        .iter()
                        .filter(|entry| {
                            peers[entry.index] == peers[group] && entry.status == Status::Unread
                        })
                        .count(),
                );
            }
        }
    }
    pub fn unread_count(&self, index: usize) -> Option<usize> {
        self.unread[index]
    }
    pub fn unread(&mut self, forward: bool) {
        if self.selected().is_none() {
            return;
        }
        let positive =
            |&candidate: &usize| self.unread[self.groups[candidate]].is_some_and(|n| n > 0);
        let candidate = if forward {
            (self.position + 1..self.groups.len()).find(positive)
        } else {
            (0..self.position).rev().find(positive)
        };
        if let Some(position) = candidate {
            self.position = position;
        }
    }
    pub fn selected(&self) -> Option<usize> {
        self.groups.get(self.position).copied()
    }
    pub fn position(&self) -> usize {
        self.position
    }
    pub fn len(&self) -> usize {
        self.groups.len()
    }
    pub fn visible(&self) -> &[usize] {
        let start = self.position / PAGE_ROWS * PAGE_ROWS;
        &self.groups[start..self.groups.len().min(start + PAGE_ROWS)]
    }
    pub fn page(&self) -> (usize, usize) {
        if self.groups.is_empty() {
            (0, 0)
        } else {
            (
                self.position / PAGE_ROWS + 1,
                self.groups.len().div_ceil(PAGE_ROWS),
            )
        }
    }
    pub fn up(&mut self) {
        self.position = self.position.saturating_sub(1);
    }
    pub fn down(&mut self) {
        self.position = (self.position + 1).min(self.groups.len().saturating_sub(1));
    }
    pub fn next(&mut self) {
        let start = (self.position / PAGE_ROWS + 1) * PAGE_ROWS;
        if start < self.groups.len() {
            self.position = start;
        }
    }
    pub fn previous(&mut self) {
        let page = self.position / PAGE_ROWS;
        if page > 0 {
            self.position = (page - 1) * PAGE_ROWS;
        }
    }
}
/// Scope before constructing or refreshing an inbox so All never escapes a group.
pub fn within_group(entries: Vec<Entry>, peers: &[(&str, u32)], group: usize) -> Vec<Entry> {
    let peer = peers[group];
    entries
        .into_iter()
        .filter(|entry| peers[entry.index] == peer)
        .collect()
}
pub fn correspondent_row(
    number: usize,
    device: u32,
    address: &str,
    unread: Option<usize>,
    selected: bool,
    unicode: bool,
) -> Zeroizing<String> {
    // Put the complete device number before the bounded account preview so two
    // retained devices remain distinguishable even with a long account label.
    let mut row = Zeroizing::new(format!(
        "{} {number:02} D{device} U:{} ",
        if selected { '>' } else { ' ' },
        unread.map_or_else(|| "?".into(), |count| count.to_string())
    ));
    let available = 39 - row.len();
    row.push_str(&compact(address, unicode, available));
    row
}

/// Bound expanded inert scalars in terminal cells, keeping private scratch zeroized.
pub fn compact(text: &str, unicode: bool, cap: usize) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::new());
    let mut width = 0;
    for c in text.chars() {
        let scalar = Zeroizing::new(if c == '\n' {
            c.escape_unicode().collect()
        } else {
            faction_terminal::text::scalar(c, unicode)
        });
        let cells = faction_terminal::text::width(&scalar);
        if width + cells > cap {
            while width >= cap && !out.is_empty() {
                width -= faction_terminal::text::cells(out.pop().unwrap());
            }
            if cap > 0 {
                out.push('~');
            }
            return out;
        }
        out.push_str(&scalar);
        width += cells;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rows(n: usize) -> Vec<Entry> {
        (0..n)
            .map(|index| Entry {
                index,
                status: Status::Unread,
            })
            .collect()
    }
    #[test]
    fn search_matches_literal_case_sensitive_unicode_fields_independently() {
        let query = Search::parse("λ.*[A]".as_bytes()).unwrap();
        assert!(query.active());
        assert!(query.matches("peerλ.*[A]@away.test", "x", "y"));
        assert!(query.matches("peer", "subject λ.*[A] suffix", "y"));
        assert!(query.matches("peer", "subject", "body λ.*[A] suffix"));
        assert!(!query.matches("peer", "subject λ.*[a]", "body λxxA"));
        assert!(!Search::parse(b"AB").unwrap().matches("A", "B", ""));
        assert!(!Search::parse(b"AB").unwrap().matches("", "A", "B"));
        assert!(
            !Search::parse("é".as_bytes())
                .unwrap()
                .matches("", "e\u{301}", "")
        );
        let clear = Search::parse(b"").unwrap();
        assert!(!clear.active());
        assert!(clear.matches("", "", ""));
    }
    #[test]
    fn search_validates_utf8_bytes_and_rejects_terminal_controls_without_truncation() {
        assert!(Search::parse(&[b'x'; 64]).is_ok());
        assert!(Search::parse("界".repeat(21).as_bytes()).is_ok());
        assert!(Search::parse("λ".repeat(32).as_bytes()).is_ok());
        assert!(Search::parse(&[b'x'; 65]).is_err());
        assert!(Search::parse("界".repeat(22).as_bytes()).is_err());
        for bytes in [
            b"\xff".as_slice(),
            b"\xc3",
            b"a\0b",
            b"a\x1bb",
            b"a\nb",
            b"a\tb",
            "a\u{202e}b".as_bytes(),
        ] {
            assert!(Search::parse(bytes).is_err());
        }
        assert!(
            Search::parse(b"  ").unwrap().active(),
            "spaces are literal, not trimmed"
        );
    }
    #[test]
    fn search_intersects_group_and_unread_retains_indices_and_refresh_selection() {
        let peers = [("bob", 1), ("carol", 1), ("bob", 2), ("bob", 1), ("bob", 1)];
        let mut entries = rows(5);
        entries[4].status = Status::Pending;
        let mut list = Inbox::new(within_group(entries.clone(), &peers, 0));
        list.search(Some(vec![1, 2, 3, 4]));
        assert_eq!(
            list.visible().iter().map(|e| e.index).collect::<Vec<_>>(),
            [4, 3]
        );
        assert!(list.filter(Filter::Unread));
        assert_eq!(list.selected().unwrap().index, 3);
        assert!(list.filter(Filter::All));
        list.down();
        list.refresh_matching(
            within_group(entries.clone(), &peers, 0),
            Some(vec![0, 3, 4]),
        );
        assert_eq!(list.selected().unwrap().index, 3);
        list.search(None);
        assert_eq!(
            list.selected().unwrap().index,
            4,
            "clear chooses newest in current scope"
        );
        list.search(Some(vec![]));
        assert_eq!(list.selected(), None);
        assert_eq!(list.page(), (0, 0));
        list.up();
        list.down();
        list.next();
        list.previous();
        assert!(list.visible().is_empty());
        assert!(list.filter(Filter::All));
        assert_eq!(list.selected(), None, "All cannot escape a query");
        entries[0].status = Status::Unknown;
        list.refresh_matching(within_group(entries, &peers, 0), Some(vec![]));
        assert!(
            !list.filter(Filter::Unread),
            "hidden unknown still rejects Unread"
        );
    }
    #[test]
    fn search_full_retention_pages_and_new_query_choose_newest() {
        let mut list = Inbox::new(rows(64));
        list.search(Some((0..64).collect()));
        assert_eq!(
            list.visible().iter().map(|e| e.index).collect::<Vec<_>>(),
            [63, 62, 61, 60, 59, 58]
        );
        for _ in 0..80 {
            list.next();
            list.down();
        }
        assert_eq!(list.page(), (11, 11));
        assert_eq!(list.selected().unwrap().index, 0);
        list.previous();
        assert_eq!(list.selected().unwrap().index, 9);
        list.search(Some(vec![1, 10, 40]));
        assert_eq!(list.selected().unwrap().index, 40);
        list.down();
        list.refresh_matching(rows(64), Some(vec![1, 10, 40, 63]));
        assert_eq!(list.selected().unwrap().index, 10);
        list.search(None);
        assert_eq!(list.selected().unwrap().index, 63);
    }
    #[test]
    fn correspondents_group_exact_account_and_device_newest_first() {
        let peers = [
            ("bob@away.test", 202),
            ("bob@away.test", 202),
            ("bob@away.test", 203),
            ("bob@away.test", 203),
            ("carol@away.test", 202),
            ("carol@away.test", 202),
            ("bob@away.test", 202),
            ("bob@away.test", 202),
        ];
        let mut groups = Correspondents::new(&peers);
        assert_eq!(groups.visible(), [7, 5, 3]);
        assert_eq!(groups.selected(), Some(7));
        groups.down();
        assert_eq!(groups.selected(), Some(5));
        let records = vec![
            Entry {
                index: 0,
                status: Status::Unread,
            },
            Entry {
                index: 1,
                status: Status::Retired,
            },
            Entry {
                index: 2,
                status: Status::Read,
            },
            Entry {
                index: 3,
                status: Status::Retired,
            },
            Entry {
                index: 4,
                status: Status::Unread,
            },
            Entry {
                index: 5,
                status: Status::Retired,
            },
            Entry {
                index: 6,
                status: Status::Unread,
            },
            Entry {
                index: 7,
                status: Status::Pending,
            },
        ];
        let mut list = Inbox::new(within_group(records.clone(), &peers, 7));
        assert_eq!(
            list.visible().iter().map(|e| e.index).collect::<Vec<_>>(),
            [7, 6, 1, 0]
        );
        assert!(list.filter(Filter::Unread));
        assert_eq!(
            list.visible().iter().map(|e| e.index).collect::<Vec<_>>(),
            [6, 0]
        );
        let mut updated = records.clone();
        updated[6].status = Status::Read;
        updated[0].status = Status::Read;
        list.refresh(within_group(updated, &peers, 7));
        assert_eq!(list.selected(), None, "last unread cannot switch to Carol");
        assert!(list.filter(Filter::All));
        assert_eq!(
            list.visible().iter().map(|e| e.index).collect::<Vec<_>>(),
            [7, 6, 1, 0]
        );
        let mut unknown = records;
        unknown[0].status = Status::Unknown;
        let mut list = Inbox::new(within_group(unknown, &peers, 7));
        assert!(!list.filter(Filter::Unread));
        assert_eq!(list.mode(), Filter::All);
        assert_eq!(list.len(), 4);
    }
    #[test]
    fn reply_refresh_keeps_original_source_and_selected_group() {
        let mut peers = vec![("bob@away.test", 202), ("carol@away.test", 202)];
        let mut groups = Correspondents::new(&peers);
        groups.down();
        assert_eq!(groups.selected(), Some(0));
        let mut list = Inbox::new(within_group(
            vec![
                Entry {
                    index: 0,
                    status: Status::Unread,
                },
                Entry {
                    index: 1,
                    status: Status::Unread,
                },
            ],
            &peers,
            0,
        ));
        peers.push(("bob@away.test", 202));
        let entries = vec![
            Entry {
                index: 0,
                status: Status::Unread,
            },
            Entry {
                index: 1,
                status: Status::Unread,
            },
            Entry {
                index: 2,
                status: Status::Pending,
            },
        ];
        list.refresh(within_group(entries, &peers, 0));
        assert_eq!(list.selected().unwrap().index, 0);
        assert_eq!(
            list.visible().iter().map(|e| e.index).collect::<Vec<_>>(),
            [2, 0]
        );
        groups.refresh(&peers);
        assert_eq!(groups.selected(), Some(2));
        assert_eq!(groups.position(), 0);
    }
    #[test]
    fn correspondent_empty_single_and_sixty_four_groups_clamp_pages() {
        let mut empty = Correspondents::new(&[]);
        empty.up();
        empty.down();
        empty.next();
        empty.previous();
        assert_eq!(empty.selected(), None);
        assert_eq!(empty.page(), (0, 0));
        assert!(empty.visible().is_empty());
        let mut one = Correspondents::new(&[("one@away.test", 1)]);
        one.down();
        one.next();
        one.up();
        one.previous();
        assert_eq!(one.selected(), Some(0));
        let peers = (1..=64).map(|d| ("same@away.test", d)).collect::<Vec<_>>();
        let mut groups = Correspondents::new(&peers);
        assert_eq!(groups.visible(), [63, 62, 61, 60, 59, 58]);
        groups.previous();
        groups.up();
        assert_eq!(groups.selected(), Some(63));
        for _ in 0..70 {
            groups.next();
            groups.down();
        }
        assert_eq!(groups.page(), (11, 11));
        assert_eq!(groups.selected(), Some(0));
        assert_eq!(groups.visible(), [3, 2, 1, 0]);
        groups.previous();
        assert_eq!(groups.selected(), Some(9));
        groups.up();
        assert_eq!(groups.selected(), Some(10));
    }
    #[test]
    fn correspondent_rows_preserve_device_digits_and_are_inert_at_thirty_nine_cells() {
        for unicode in [false, true] {
            for device in [1, 202, 203, 2_147_483_647] {
                let row = correspondent_row(
                    64,
                    device,
                    &"λ界\x1b\u{202e}\nlong@away.test".repeat(30),
                    Some(64),
                    true,
                    unicode,
                );
                assert!(row.starts_with(&format!("> 64 D{device} ")));
                assert!(faction_terminal::text::width(&row) <= 39);
                assert!(!row.contains('\x1b') && !row.contains('\u{202e}') && !row.contains('\n'));
                assert!(row.ends_with('~'));
            }
        }
        assert_ne!(
            correspondent_row(1, 202, "same@away.test", Some(0), false, false),
            correspondent_row(1, 203, "same@away.test", Some(0), false, false)
        );
    }
    #[test]
    fn empty_and_single_never_wrap_or_open_out_of_range() {
        let mut empty = Inbox::new(rows(0));
        empty.down();
        empty.up();
        empty.next();
        empty.previous();
        assert_eq!(empty.selected(), None);
        assert_eq!(empty.page(), (0, 0));
        assert!(empty.visible().is_empty());
        let mut one = Inbox::new(rows(1));
        one.down();
        one.next();
        one.up();
        one.previous();
        assert_eq!(one.selected().unwrap().index, 0);
        assert_eq!(one.page(), (1, 1));
    }
    #[test]
    fn newest_first_six_rows_and_partial_page_clamp_selection() {
        let mut list = Inbox::new(rows(7));
        assert_eq!(
            list.visible().iter().map(|e| e.index).collect::<Vec<_>>(),
            [6, 5, 4, 3, 2, 1]
        );
        assert_eq!(list.selected().unwrap().index, 6);
        list.up();
        list.previous();
        assert_eq!(list.selected().unwrap().index, 6);
        list.next();
        assert_eq!(list.page(), (2, 2));
        assert_eq!(list.visible()[0].index, 0);
        list.next();
        list.down();
        assert_eq!(list.selected().unwrap().index, 0);
        list.previous();
        assert_eq!(list.selected().unwrap().index, 6);
        for _ in 0..6 {
            list.down();
        }
        assert_eq!(list.page(), (2, 2));
        list.up();
        assert_eq!(list.page(), (1, 2));
        assert_eq!(list.selected().unwrap().index, 1);
        list.previous();
        assert_eq!(list.selected().unwrap().index, 1);
    }
    #[test]
    fn full_retention_is_eleven_pages_and_only_four_final_rows() {
        let mut list = Inbox::new(rows(64));
        for _ in 0..20 {
            list.next();
        }
        assert_eq!(list.page(), (11, 11));
        assert_eq!(
            list.visible().iter().map(|e| e.index).collect::<Vec<_>>(),
            [3, 2, 1, 0]
        );
        for _ in 0..80 {
            list.down();
        }
        assert_eq!(list.selected().unwrap().index, 0);
        assert!(list.visible().len() <= 6);
    }
    #[test]
    fn unread_filter_excludes_sent_and_read_refresh_keeps_original_indices() {
        let entries = vec![
            Entry {
                index: 0,
                status: Status::Unread,
            },
            Entry {
                index: 1,
                status: Status::Pending,
            },
            Entry {
                index: 2,
                status: Status::Read,
            },
            Entry {
                index: 3,
                status: Status::Retired,
            },
            Entry {
                index: 4,
                status: Status::Unread,
            },
        ];
        let mut list = Inbox::new(entries.clone());
        assert!(list.filter(Filter::Unread));
        assert_eq!(
            list.visible().iter().map(|e| e.index).collect::<Vec<_>>(),
            [4, 0]
        );
        let mut updated = entries;
        updated[4].status = Status::Read;
        list.refresh(updated.clone());
        assert_eq!(list.selected().unwrap().index, 0);
        updated[0].status = Status::Read;
        list.refresh(updated);
        assert_eq!(list.selected(), None);
        assert!(list.filter(Filter::All));
        assert_eq!(list.selected().unwrap().index, 4);
    }
    #[test]
    fn disabled_tracking_rejects_unread_filter_instead_of_inventing_zero() {
        let mut list = Inbox::new(vec![Entry {
            index: 0,
            status: Status::Unknown,
        }]);
        assert!(!list.filter(Filter::Unread));
        assert_eq!(list.mode(), Filter::All);
        assert_eq!(list.selected().unwrap().status, Status::Unknown);
    }
    #[test]
    fn forty_column_subjects_are_inert_and_bounded_in_both_modes() {
        for unicode in [false, true] {
            let text = compact(
                "λ界\x1b]52;c;hostile\x07\u{202e}safe\n".repeat(20).as_str(),
                unicode,
                21,
            );
            assert!(faction_terminal::text::width(&text) <= 21);
            assert!(
                !text.contains('\x1b')
                    && !text.contains('\x07')
                    && !text.contains('\u{202e}')
                    && !text.contains('\n')
            );
            assert!(text.ends_with('~'));
        }
        assert_eq!(compact("abc", false, 3).as_str(), "abc");
        assert_eq!(compact("界", true, 1).as_str(), "~");
    }
}
