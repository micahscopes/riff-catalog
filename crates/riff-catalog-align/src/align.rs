//! Pairing the nodes of two prepared graphs. Reads digests, sizes and structure
//! only; hashes nothing and never recurses.

use std::collections::{BTreeMap, VecDeque};

use riff_catalog_core::Digest;

use crate::lcs::{Lcs, lcs};
use crate::prepare::{Child, NONE, Prepared, is_set};
use crate::{AlignError, AlignOptions, Alignment, KeyUse, MatchedBy, NodeId};

/// Candidate pairs of one digest bucket above which its two sides are zipped in
/// order instead of scored.
const MAX_SCORED_PAIRS: usize = 4096;

/// Pair the nodes of two prepared graphs. The thresholds and the use of keys are
/// those the graphs were prepared with.
///
/// Fails with [`AlignError::OptionsDiffer`] when the graphs were prepared with
/// different options: digests made under another level or other matching
/// dimensions do not say whether nodes agree.
///
/// Stages, in order:
///
/// 0. With [`KeyUse::Anchor`], nodes with equal keys.
/// 1. Identical subtrees of at least `min_global` nodes that are unique on both
///    sides, largest first, with the nodes below their heads.
/// 2. The roots, then inside each pair of paired nodes, their children by label:
///    sequences by longest common subsequence, then equal siblings the
///    subsequence left out, then, inside the gaps, by overlap between containers
///    with equal own facts and by kind; unordered groups by digest, by overlap
///    between containers with equal own facts, by own facts and by kind.
/// 3. Identical subtrees that repeat, by where they sit.
/// 4. Containers from the bottom up, by how much of their matched content lies
///    in the same container on the other side.
/// 5. Cycles no earlier stage paired, member by member through equal per-node digests.
pub fn align(l: &Prepared, r: &Prepared) -> Result<Alignment, AlignError> {
    if l.options != r.options {
        return Err(AlignError::OptionsDiffer {
            left: Box::new(l.options.clone()),
            right: Box::new(r.options.clone()),
        });
    }
    let options = &l.options;
    let mut aligner = Aligner {
        l,
        r,
        options,
        left: vec![None; l.len()],
        right: vec![None; r.len()],
        work: VecDeque::new(),
        gave_up_gaps: 0,
    };
    if options.keys == KeyUse::Anchor {
        aligner.anchor();
    }
    let (entries, repeated) = aligner.identical_subtrees();
    aligner.roots();
    aligner.drain();
    aligner.repeated(&entries, &repeated);
    aligner.containers();
    aligner.cycles();
    Ok(Alignment {
        left: aligner.left,
        right: aligner.right,
        gave_up_gaps: aligner.gave_up_gaps,
    })
}

/// What the common subsequence of two groups of children compares: nodes
/// paired with each other, or unpaired nodes by content.
#[derive(PartialEq, Eq, Hash)]
enum Token {
    Paired(u32),
    Content(Digest),
}

/// The nodes of one digest that are unpaired on both sides, as a range of the
/// sorted entries: left nodes in `start..mid`, right nodes in `mid..end`.
struct Bucket {
    size: u32,
    digest: Digest,
    start: usize,
    mid: usize,
    end: usize,
}

/// (digest, is_right, id)
type Entry = (Digest, bool, u32);

/// A candidate pair of containers and the number of matched nodes they share.
struct Overlap {
    left: u32,
    right: u32,
    shared: u32,
    total: u64,
}

struct Aligner<'a> {
    l: &'a Prepared,
    r: &'a Prepared,
    options: &'a AlignOptions,
    left: Vec<Option<(NodeId, MatchedBy)>>,
    right: Vec<Option<NodeId>>,
    /// Pairs whose children are still to be matched in context.
    work: VecDeque<(u32, u32)>,
    /// The gaps, summed over every common subsequence, that were too large to
    /// solve and had nothing to anchor on.
    gave_up_gaps: u32,
}

impl Aligner<'_> {
    fn left_free(&self, x: u32) -> bool {
        self.left[x as usize].is_none()
    }

    fn right_free(&self, y: u32) -> bool {
        self.right[y as usize].is_none()
    }

    /// The right partner of a left node.
    fn partner_of_left(&self, x: u32) -> Option<u32> {
        self.left[x as usize].map(|(partner, _)| partner.0)
    }

    /// Record a pair of free nodes.
    fn set(&mut self, x: u32, y: u32, how: MatchedBy) {
        debug_assert!(self.left_free(x) && self.right_free(y));
        self.left[x as usize] = Some((NodeId(y), how));
        self.right[y as usize] = Some(NodeId(x));
    }

    /// Pair two free nodes. When their digests are equal everything below them
    /// is paired too.
    fn pair(&mut self, x: u32, y: u32, how: MatchedBy) {
        self.set(x, y, how);
        if self.l.digest[x as usize] == self.r.digest[y as usize] {
            self.zip_below(x, y);
        }
    }

    /// [`pair`](Self::pair), and when the digests differ, queue the pair so that
    /// its children are matched in context.
    fn pair_and_queue(&mut self, x: u32, y: u32, how: MatchedBy) {
        self.pair(x, y, how);
        if self.l.digest[x as usize] != self.r.digest[y as usize] {
            self.work.push_back((x, y));
        }
    }

    /// Pair the descendants of two nodes with equal digests: their unpaired
    /// children sorted by (label, ordinal, digest) agree entry by entry, and
    /// equal entries pair in id order.
    fn zip_below(&mut self, x: u32, y: u32) {
        let (l, r) = (self.l, self.r);
        let mut stack = vec![(x, y)];
        while let Some((x, y)) = stack.pop() {
            let lc: Vec<&Child> = l.children[x as usize]
                .iter()
                .filter(|c| self.left_free(c.id))
                .collect();
            let rc: Vec<&Child> = r.children[y as usize]
                .iter()
                .filter(|c| self.right_free(c.id))
                .collect();
            let (mut i, mut j) = (0, 0);
            while i < lc.len() && j < rc.len() {
                let (a, b) = (lc[i], rc[j]);
                let order = (&a.label, a.ordinal, &l.digest[a.id as usize]).cmp(&(
                    &b.label,
                    b.ordinal,
                    &r.digest[b.id as usize],
                ));
                match order {
                    std::cmp::Ordering::Less => i += 1,
                    std::cmp::Ordering::Greater => j += 1,
                    std::cmp::Ordering::Equal => {
                        if self.left_free(a.id) && self.right_free(b.id) {
                            self.set(a.id, b.id, MatchedBy::InsideIdentical);
                            stack.push((a.id, b.id));
                        }
                        i += 1;
                        j += 1;
                    }
                }
            }
        }
    }

    /// Stage 0: nodes with equal keys.
    fn anchor(&mut self) {
        let (l, r) = (self.l, self.r);
        // Both sides in key order, so that equal keys meet.
        let mut pairs = Vec::new();
        let (mut i, mut j) = (0, 0);
        while i < l.by_key.len() && j < r.by_key.len() {
            let (x, y) = (l.by_key[i], r.by_key[j]);
            match l.keys[x as usize].cmp(&r.keys[y as usize]) {
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
                std::cmp::Ordering::Equal => {
                    self.set(x, y, MatchedBy::Key);
                    pairs.push((x, y));
                    i += 1;
                    j += 1;
                }
            }
        }
        // The pairs are worked off in the order of the left ids, whatever the keys are.
        pairs.sort_unstable();
        for (x, y) in pairs {
            if l.digest[x as usize] == r.digest[y as usize] {
                self.zip_below(x, y);
            } else {
                self.work.push_back((x, y));
            }
        }
    }

    /// The only root of each side, when the kinds agree.
    fn root_pair(&self) -> Option<(u32, u32)> {
        let (l, r) = (self.l, self.r);
        match (&l.roots[..], &r.roots[..]) {
            (&[x], &[y]) if l.kinds[x as usize] == r.kinds[y as usize] => Some((x, y)),
            _ => None,
        }
    }

    /// Stage 1: identical subtrees that are unique on both sides. Returns the
    /// sorted entries and the buckets with several nodes on a side, in visiting
    /// order, for stage 3.
    fn identical_subtrees(&mut self) -> (Vec<Entry>, Vec<Bucket>) {
        let (l, r) = (self.l, self.r);
        let min = self.options.min_global;
        let root_pair = self.root_pair();

        let mut entries: Vec<Entry> = Vec::new();
        for x in 0..l.len() as u32 {
            if l.size[x as usize] >= min && self.left_free(x) {
                entries.push((l.digest[x as usize], false, x));
            }
        }
        for y in 0..r.len() as u32 {
            if r.size[y as usize] >= min && self.right_free(y) {
                entries.push((r.digest[y as usize], true, y));
            }
        }
        entries.sort_unstable();

        let mut buckets = Vec::new();
        let mut start = 0;
        while start < entries.len() {
            let mut end = start;
            while end < entries.len() && entries[end].0 == entries[start].0 {
                end += 1;
            }
            let mid = start
                + entries[start..end]
                    .iter()
                    .take_while(|entry| !entry.1)
                    .count();
            if mid > start && end > mid {
                let size = entries[start..end]
                    .iter()
                    .map(|&(_, right, id)| {
                        if right {
                            r.size[id as usize]
                        } else {
                            l.size[id as usize]
                        }
                    })
                    .max()
                    .unwrap_or(0);
                buckets.push(Bucket {
                    size,
                    digest: entries[start].0,
                    start,
                    mid,
                    end,
                });
            }
            start = end;
        }
        buckets.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.digest.cmp(&b.digest)));

        let mut repeated = Vec::new();
        for bucket in buckets {
            let lefts = self.free_left(&entries[bucket.start..bucket.mid]);
            let rights = self.free_right(&entries[bucket.mid..bucket.end]);
            match (&lefts[..], &rights[..]) {
                (&[], _) | (_, &[]) => {}
                (&[x], &[y]) => {
                    let how = if root_pair == Some((x, y)) {
                        MatchedBy::Root
                    } else {
                        MatchedBy::IdenticalSubtree
                    };
                    self.pair(x, y, how);
                }
                _ => repeated.push(bucket),
            }
        }
        (entries, repeated)
    }

    fn free_left(&self, entries: &[Entry]) -> Vec<u32> {
        entries
            .iter()
            .map(|entry| entry.2)
            .filter(|&x| self.left_free(x))
            .collect()
    }

    fn free_right(&self, entries: &[Entry]) -> Vec<u32> {
        entries
            .iter()
            .map(|entry| entry.2)
            .filter(|&y| self.right_free(y))
            .collect()
    }

    /// Start of stage 2: pair the roots.
    fn roots(&mut self) {
        let (l, r) = (self.l, self.r);
        if let Some((x, y)) = self.root_pair() {
            if self.left_free(x) && self.right_free(y) {
                self.pair_and_queue(x, y, MatchedBy::Root);
            }
        } else {
            // Several roots, or roots of different kinds: an unordered group
            // under a root that neither graph has.
            let ul: Vec<u32> = l
                .roots
                .iter()
                .copied()
                .filter(|&x| self.left_free(x))
                .collect();
            let ur: Vec<u32> = r
                .roots
                .iter()
                .copied()
                .filter(|&y| self.right_free(y))
                .collect();
            self.set_group(&ul, &ur);
        }
    }

    /// Stage 2: match the children of queued pairs until no pair is queued.
    fn drain(&mut self) {
        while let Some((x, y)) = self.work.pop_front() {
            self.context(x, y);
        }
    }

    /// Match the children of a pair, label by label.
    fn context(&mut self, x: u32, y: u32) {
        let (l, r) = (self.l, self.r);
        let lg: Vec<&[Child]> = l.groups(x).collect();
        let rg: Vec<&[Child]> = r.groups(y).collect();
        let (mut i, mut j) = (0, 0);
        while i < lg.len() && j < rg.len() {
            match lg[i][0].label.cmp(&rg[j][0].label) {
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
                std::cmp::Ordering::Equal => {
                    if is_set(lg[i], rg[j]) {
                        let ul: Vec<u32> = lg[i]
                            .iter()
                            .map(|c| c.id)
                            .filter(|&c| self.left_free(c))
                            .collect();
                        let ur: Vec<u32> = rg[j]
                            .iter()
                            .map(|c| c.id)
                            .filter(|&c| self.right_free(c))
                            .collect();
                        self.set_group(&ul, &ur);
                    } else {
                        self.seq_group(x, y, lg[i], rg[j]);
                    }
                    i += 1;
                    j += 1;
                }
            }
        }
    }

    /// An ordered group: the longest common subsequence of what is left of the
    /// group, then the children still unpaired whose digests are equal, wherever
    /// they sit, then each gap between the subsequence's pairs.
    fn seq_group(&mut self, x: u32, y: u32, gl: &[Child], gr: &[Child]) {
        let (l, r) = (self.l, self.r);
        let label = &gl[0].label;
        // A node paired with something outside this group is not part of it.
        let lv: Vec<u32> = gl
            .iter()
            .map(|c| c.id)
            .filter(|&c| match self.partner_of_left(c) {
                None => true,
                Some(m) => r.parents[m as usize]
                    .iter()
                    .any(|p| p.parent == y && p.label == *label),
            })
            .collect();
        let rv: Vec<u32> = gr
            .iter()
            .map(|c| c.id)
            .filter(|&d| match self.right[d as usize] {
                None => true,
                Some(c) => l.parents[c.0 as usize]
                    .iter()
                    .any(|p| p.parent == x && p.label == *label),
            })
            .collect();
        let lt: Vec<Token> = lv
            .iter()
            .map(|&c| match self.partner_of_left(c) {
                Some(m) => Token::Paired(m),
                None => Token::Content(l.digest[c as usize]),
            })
            .collect();
        let rt: Vec<Token> = rv
            .iter()
            .map(|&d| match self.right[d as usize] {
                Some(_) => Token::Paired(d),
                None => Token::Content(r.digest[d as usize]),
            })
            .collect();

        let Lcs {
            pairs,
            gave_up_gaps,
        } = lcs(&lt, &rt);
        self.gave_up_gaps += gave_up_gaps;
        for &(i, j) in &pairs {
            let (c, d) = (lv[i], rv[j]);
            if self.left_free(c) && self.right_free(d) {
                self.pair(c, d, MatchedBy::IdenticalSubtree);
            }
        }
        // What the subsequence left out and the other side has too, in another
        // place: a small sibling that moved. The anchors stay, so only the nodes
        // outside the subsequence are reported as moved.
        self.pair_equal(&lv, &rv);
        let (mut from_left, mut from_right) = (0, 0);
        for k in 0..=pairs.len() {
            let (to_left, to_right) = pairs.get(k).copied().unwrap_or((lv.len(), rv.len()));
            let ul: Vec<u32> = lv[from_left..to_left]
                .iter()
                .copied()
                .filter(|&c| self.left_free(c))
                .collect();
            let ur: Vec<u32> = rv[from_right..to_right]
                .iter()
                .copied()
                .filter(|&d| self.right_free(d))
                .collect();
            self.gap(ul, ur);
            (from_left, from_right) = (to_left + 1, to_right + 1);
        }
    }

    /// The unpaired nodes between two anchors of a sequence: pair containers by
    /// overlap when their own facts are equal, then what remains by kind in
    /// order, for the kinds that the gap holds in equal numbers on both sides.
    /// Any other node stays unpaired: with unequal numbers it is not known which
    /// one became which, and a guess would report a change that did not happen.
    fn gap(&mut self, mut ul: Vec<u32>, mut ur: Vec<u32>) {
        if ul.is_empty() || ur.is_empty() {
            return;
        }
        let (l, r) = (self.l, self.r);
        self.overlap_pairs(&ul, &ur, true);
        ul.retain(|&x| self.left_free(x));
        ur.retain(|&y| self.right_free(y));
        // Per kind: how many nodes the gap holds on the left and on the right.
        let mut counts: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for &x in &ul {
            counts.entry(l.kinds[x as usize].as_ref()).or_default().0 += 1;
        }
        for &y in &ur {
            counts.entry(r.kinds[y as usize].as_ref()).or_default().1 += 1;
        }
        ul.retain(|&x| {
            let (on_left, on_right) = counts[l.kinds[x as usize].as_ref()];
            on_left == on_right
        });
        ur.retain(|&y| {
            let (on_left, on_right) = counts[r.kinds[y as usize].as_ref()];
            on_left == on_right
        });
        let lk: Vec<&str> = ul.iter().map(|&x| l.kinds[x as usize].as_ref()).collect();
        let rk: Vec<&str> = ur.iter().map(|&y| r.kinds[y as usize].as_ref()).collect();
        let Lcs {
            pairs,
            gave_up_gaps,
        } = lcs(&lk, &rk);
        self.gave_up_gaps += gave_up_gaps;
        for (i, j) in pairs {
            let (x, y) = (ul[i], ur[j]);
            if self.left_free(x) && self.right_free(y) {
                self.pair_and_queue(x, y, MatchedBy::Sequence);
            }
        }
    }

    /// Pair the free nodes of two groups that have equal digests: both sides
    /// sorted by digest, and each run of equal digests zipped in id order, so
    /// that no key decides which twin pairs with which. Returns the nodes that
    /// are still free, in digest order.
    fn pair_equal(&mut self, ul: &[u32], ur: &[u32]) -> (Vec<u32>, Vec<u32>) {
        let (l, r) = (self.l, self.r);
        let mut ls: Vec<(Digest, u32)> = ul
            .iter()
            .filter(|&&x| self.left_free(x))
            .map(|&x| (l.digest[x as usize], x))
            .collect();
        let mut rs: Vec<(Digest, u32)> = ur
            .iter()
            .filter(|&&y| self.right_free(y))
            .map(|&y| (r.digest[y as usize], y))
            .collect();
        ls.sort_unstable();
        ls.dedup();
        rs.sort_unstable();
        rs.dedup();
        let (mut i, mut j) = (0, 0);
        while i < ls.len() && j < rs.len() {
            let (x, y) = (ls[i].1, rs[j].1);
            if !self.left_free(x) {
                i += 1;
            } else if !self.right_free(y) {
                j += 1;
            } else {
                match ls[i].0.cmp(&rs[j].0) {
                    std::cmp::Ordering::Less => i += 1,
                    std::cmp::Ordering::Greater => j += 1,
                    std::cmp::Ordering::Equal => {
                        self.pair(x, y, MatchedBy::IdenticalSubtree);
                        i += 1;
                        j += 1;
                    }
                }
            }
        }
        let ul: Vec<u32> = ls
            .iter()
            .map(|entry| entry.1)
            .filter(|&x| self.left_free(x))
            .collect();
        let ur: Vec<u32> = rs
            .iter()
            .map(|entry| entry.1)
            .filter(|&y| self.right_free(y))
            .collect();
        (ul, ur)
    }

    /// An unordered group: equal digests pair in id order, then containers with
    /// equal own facts by overlap, then the only container with its own facts on
    /// each side, then the only node of its kind.
    ///
    /// A container whose contents changed keeps its own facts, which is what
    /// the third step reads. A node without children has nothing that changed
    /// but its dependencies, so its own facts do not say which node it is.
    fn set_group(&mut self, ul: &[u32], ur: &[u32]) {
        let (l, r) = (self.l, self.r);
        let (ul, ur) = self.pair_equal(ul, ur);
        if ul.is_empty() || ur.is_empty() {
            return;
        }
        self.overlap_pairs(&ul, &ur, true);
        self.pair_only(
            &ul,
            &ur,
            |p, x| p.local[x as usize],
            |x, y| l.has_children(x) || r.has_children(y),
        );
        self.pair_only(&ul, &ur, |p, x| p.kinds[x as usize].clone(), |_, _| true);
    }

    /// Pair the free nodes of two groups that are the only ones with their `key`
    /// on each side and for which `accept` holds. With several on a side,
    /// nothing says which is which.
    fn pair_only<K: Ord>(
        &mut self,
        ul: &[u32],
        ur: &[u32],
        key: impl Fn(&Prepared, u32) -> K,
        accept: impl Fn(u32, u32) -> bool,
    ) {
        let (l, r) = (self.l, self.r);
        let mut lefts: BTreeMap<K, Vec<u32>> = BTreeMap::new();
        let mut rights: BTreeMap<K, Vec<u32>> = BTreeMap::new();
        for &x in ul.iter().filter(|&&x| self.left_free(x)) {
            lefts.entry(key(l, x)).or_default().push(x);
        }
        for &y in ur.iter().filter(|&&y| self.right_free(y)) {
            rights.entry(key(r, y)).or_default().push(y);
        }
        for (k, xs) in &lefts {
            if let (&[x], Some(&[y])) = (&xs[..], rights.get(k).map(|ys| &ys[..]))
                && accept(x, y)
                && self.left_free(x)
                && self.right_free(y)
            {
                self.pair_and_queue(x, y, MatchedBy::OnlyOfKind);
            }
        }
    }

    /// Pair containers of one kind whose matched descendants largely coincide:
    /// the shared count is the matched descendants of one whose partners lie below
    /// the other, and the share is twice that over the sum of the two sizes. Best
    /// share first, then the lower left id, then the lower right id. With
    /// `same_local`, only containers whose own facts are equal are candidates.
    fn overlap_pairs(&mut self, ul: &[u32], ur: &[u32], same_local: bool) {
        let (l, r) = (self.l, self.r);
        let mut lefts: Vec<u32> = ul.iter().copied().filter(|&x| self.left_free(x)).collect();
        let mut rights: Vec<u32> = ur.iter().copied().filter(|&y| self.right_free(y)).collect();
        lefts.sort_unstable();
        lefts.dedup();
        rights.sort_unstable();
        rights.dedup();

        let mut candidates: Vec<Overlap> = Vec::new();
        let mut hits: Vec<usize> = Vec::new();
        for &a in &lefts {
            hits.clear();
            let below = a as usize + 1..(a as usize + l.size[a as usize] as usize).min(l.len());
            for d in below {
                let Some(partner) = self.partner_of_left(d as u32) else {
                    continue;
                };
                // The right candidate whose subtree holds the partner, if any.
                let at = rights.partition_point(|&b| b <= partner);
                if at == 0 {
                    continue;
                }
                let b = rights[at - 1];
                if partner < b + r.size[b as usize]
                    && l.kinds[a as usize] == r.kinds[b as usize]
                    && (!same_local || l.local[a as usize] == r.local[b as usize])
                {
                    hits.push(at - 1);
                }
            }
            hits.sort_unstable();
            let mut k = 0;
            while k < hits.len() {
                let mut end = k;
                while end < hits.len() && hits[end] == hits[k] {
                    end += 1;
                }
                let b = rights[hits[k]];
                candidates.push(Overlap {
                    left: a,
                    right: b,
                    shared: (end - k) as u32,
                    total: l.size[a as usize] as u64 + r.size[b as usize] as u64,
                });
                k = end;
            }
        }
        let percent = self.options.min_overlap_percent as u64;
        candidates.retain(|c| 200 * c.shared as u64 >= percent * c.total);
        candidates.sort_by(|p, q| {
            // Larger share first: shared / total compared by cross multiplication.
            (q.shared as u64 * p.total)
                .cmp(&(p.shared as u64 * q.total))
                .then_with(|| p.left.cmp(&q.left))
                .then_with(|| p.right.cmp(&q.right))
        });
        for c in candidates {
            if self.left_free(c.left) && self.right_free(c.right) {
                self.pair_and_queue(c.left, c.right, MatchedBy::ContainerOverlap);
            }
        }
    }

    /// Stage 3: identical subtrees that occur several times on a side, paired by
    /// where they sit, bucket by bucket in the order of stage 1.
    fn repeated(&mut self, entries: &[Entry], buckets: &[Bucket]) {
        let (l, r) = (self.l, self.r);
        let (n_left, n_right) = (l.len() as u64, r.len() as u64);
        for bucket in buckets {
            let lefts = self.free_left(&entries[bucket.start..bucket.mid]);
            let rights = self.free_right(&entries[bucket.mid..bucket.end]);
            if lefts.is_empty() || rights.is_empty() {
                continue;
            }

            let mut pairs: Vec<(u32, u32)> = Vec::new();
            if lefts.len() * rights.len() > MAX_SCORED_PAIRS {
                pairs.extend(lefts.iter().copied().zip(rights.iter().copied()));
            } else {
                let near_left: Vec<Option<u32>> =
                    lefts.iter().map(|&x| self.near_matched(x, true)).collect();
                let near_right: Vec<Option<u32>> = rights
                    .iter()
                    .map(|&y| self.near_matched(y, false))
                    .collect();
                // (does not correspond, rank distance over graph size, left, right)
                let mut scored: Vec<(bool, u64, u32, u32)> =
                    Vec::with_capacity(lefts.len() * rights.len());
                for (i, &x) in lefts.iter().enumerate() {
                    for (j, &y) in rights.iter().enumerate() {
                        let corresponds = match (near_left[i], near_right[j]) {
                            (Some(p), Some(q)) => self.partner_of_left(p) == Some(q),
                            (None, None) => true,
                            _ => false,
                        };
                        let distance = (x as u64 * n_right).abs_diff(y as u64 * n_left);
                        scored.push((!corresponds, distance, x, y));
                    }
                }
                scored.sort_unstable();
                pairs.extend(scored.into_iter().map(|(_, _, x, y)| (x, y)));
            }

            let mut accepted: Vec<(u32, u32)> = Vec::new();
            for (x, y) in pairs {
                if self.left_free(x) && self.right_free(y) {
                    self.pair(x, y, MatchedBy::IdenticalSubtree);
                    accepted.push((x, y));
                }
            }

            // A new pair can anchor what was ambiguous in its parents' groups.
            let mut parents: Vec<(u32, u32)> = Vec::new();
            for &(x, y) in &accepted {
                let (px, py) = (l.span_parent[x as usize], r.span_parent[y as usize]);
                if px != NONE
                    && py != NONE
                    && self.partner_of_left(px) == Some(py)
                    && (l.children[px as usize].iter().any(|c| self.left_free(c.id))
                        || r.children[py as usize]
                            .iter()
                            .any(|c| self.right_free(c.id)))
                {
                    parents.push((px, py));
                }
            }
            parents.sort_unstable();
            parents.dedup();
            self.work.extend(parents);
            self.drain();
        }
    }

    /// The nearest paired ancestor of a node on one side, going up the walk.
    fn near_matched(&self, node: u32, left: bool) -> Option<u32> {
        let parents = if left {
            &self.l.span_parent
        } else {
            &self.r.span_parent
        };
        let mut up = parents[node as usize];
        while up != NONE {
            let paired = if left {
                !self.left_free(up)
            } else {
                !self.right_free(up)
            };
            if paired {
                return Some(up);
            }
            up = parents[up as usize];
        }
        None
    }

    /// Stage 4: containers from the bottom up. An unpaired left node with
    /// children takes the best overlap, at or above the threshold, among the
    /// unpaired right nodes of its kind that lie above the partners of its paired
    /// descendants. The search goes up from each partner and stops at the first
    /// paired ancestor; the overlap counts every paired descendant.
    fn containers(&mut self) {
        let (l, r) = (self.l, self.r);
        let percent = self.options.min_overlap_percent as u64;
        // The left node that last walked through each right node, so that each
        // walk stops where an earlier one went on.
        let mut walked = vec![NONE; r.len()];
        let mut partners: Vec<u32> = Vec::new();
        let mut candidates: Vec<u32> = Vec::new();
        for a in (0..l.len() as u32).rev() {
            if !self.left_free(a) || !l.has_children(a) {
                continue;
            }
            partners.clear();
            candidates.clear();
            let end = (a as usize + l.size[a as usize] as usize).min(l.len());
            for d in a as usize + 1..end {
                let Some(partner) = self.partner_of_left(d as u32) else {
                    continue;
                };
                partners.push(partner);
                let mut up = r.span_parent[partner as usize];
                while up != NONE && self.right_free(up) && walked[up as usize] != a {
                    walked[up as usize] = a;
                    if r.kinds[up as usize] == l.kinds[a as usize] {
                        candidates.push(up);
                    }
                    up = r.span_parent[up as usize];
                }
            }
            partners.sort_unstable();
            candidates.sort_unstable();
            // (right node, shared, total) of the best candidate so far.
            let mut best: Option<(u32, u64, u64)> = None;
            for &b in &candidates {
                let below = b + r.size[b as usize];
                let shared = (partners.partition_point(|&p| p < below)
                    - partners.partition_point(|&p| p < b)) as u64;
                let total = l.size[a as usize] as u64 + r.size[b as usize] as u64;
                // Ascending b, so a later equal share never replaces an earlier one.
                if 200 * shared >= percent * total
                    && best.is_none_or(|(_, s, t)| shared * t > s * total)
                {
                    best = Some((b, shared, total));
                }
            }
            if let Some((b, _, _)) = best {
                self.pair_and_queue(a, b, MatchedBy::ContainerOverlap);
                self.drain();
            }
        }
    }

    /// Stage 5: cycles that nothing paired. Components with equal digests pair
    /// in id order, and their members by per-node digest.
    fn cycles(&mut self) {
        let (l, r) = (self.l, self.r);
        let mut ls: Vec<(Digest, u32, usize)> = Vec::new();
        for (index, members) in l.components.iter().enumerate() {
            if members.len() > 1 && members.iter().all(|&m| self.left_free(m)) {
                ls.push((l.comp_digest[index], members[0], index));
            }
        }
        let mut rs: Vec<(Digest, u32, usize)> = Vec::new();
        for (index, members) in r.components.iter().enumerate() {
            if members.len() > 1 && members.iter().all(|&m| self.right_free(m)) {
                rs.push((r.comp_digest[index], members[0], index));
            }
        }
        ls.sort_unstable();
        rs.sort_unstable();
        let (mut i, mut j) = (0, 0);
        while i < ls.len() && j < rs.len() {
            match ls[i].0.cmp(&rs[j].0) {
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
                std::cmp::Ordering::Equal => {
                    let (left_members, right_members) =
                        (&l.components[ls[i].2], &r.components[rs[j].2]);
                    if left_members.iter().all(|&m| self.left_free(m))
                        && right_members.iter().all(|&m| self.right_free(m))
                    {
                        self.pair_members(left_members, right_members);
                    }
                    i += 1;
                    j += 1;
                }
            }
        }
    }

    /// Pair the members of two cycle components by per-node digest, equal
    /// digests in id order.
    fn pair_members(&mut self, left_members: &[u32], right_members: &[u32]) {
        let (l, r) = (self.l, self.r);
        let mut ls: Vec<(Digest, u32)> = left_members
            .iter()
            .map(|&m| (l.digest[m as usize], m))
            .collect();
        let mut rs: Vec<(Digest, u32)> = right_members
            .iter()
            .map(|&m| (r.digest[m as usize], m))
            .collect();
        ls.sort_unstable();
        rs.sort_unstable();
        let (mut i, mut j) = (0, 0);
        while i < ls.len() && j < rs.len() {
            let (x, y) = (ls[i].1, rs[j].1);
            if !self.left_free(x) {
                i += 1;
            } else if !self.right_free(y) {
                j += 1;
            } else {
                match ls[i].0.cmp(&rs[j].0) {
                    std::cmp::Ordering::Less => i += 1,
                    std::cmp::Ordering::Greater => j += 1,
                    std::cmp::Ordering::Equal => {
                        self.pair(x, y, MatchedBy::CycleColour);
                        i += 1;
                        j += 1;
                    }
                }
            }
        }
    }
}
