use files_vfs::{Listing, SortSpec};
use files_win::{FILE_ATTRIBUTE_DIRECTORY, RawEntry};
use proptest::collection::vec;
use proptest::prelude::*;

fn raw((name, dir, size): &(String, bool, u64)) -> RawEntry {
    RawEntry {
        name: name.encode_utf16().collect(),
        attributes: if *dir { FILE_ATTRIBUTE_DIRECTORY } else { 0x20 },
        size: *size,
        created: 0,
        modified: 0,
        accessed: 0,
        file_id: 0,
        reparse_tag: 0,
    }
}

proptest! {
    /// Streaming batches must give exactly the order a single batch gives.
    #[test]
    fn batch_order_does_not_change_the_result(
        entries in vec(("[a-zA-Z0-9]{1,12}", any::<bool>(), 0u64..1_000_000), 0..300),
        splits in vec(0usize..300, 0..10),
    ) {
        let all: Vec<RawEntry> = entries.iter().map(raw).collect();
        let mut whole = Listing::new(SortSpec::default());
        whole.push_batch(&all);

        let mut cuts: Vec<usize> = splits.into_iter().map(|s| s.min(all.len())).collect();
        cuts.push(0);
        cuts.push(all.len());
        cuts.sort_unstable();
        cuts.dedup();
        let mut streamed = Listing::new(SortSpec::default());
        for pair in cuts.windows(2) {
            streamed.push_batch(&all[pair[0]..pair[1]]);
        }

        prop_assert_eq!(whole.window(0, usize::MAX), streamed.window(0, usize::MAX));
    }
}
