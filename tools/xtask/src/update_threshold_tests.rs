use super::*;
use crate::update_fixtures::RepositoryFixture;

fn provision(fixture: &RepositoryFixture) -> (tempfile::TempDir, Store) {
    let parent = tempfile::tempdir().unwrap();
    let store = Store::provision(
        &parent.path().join("store"),
        &fixture.root,
        &digest(&fixture.root),
        b"confirmed initial image",
        1,
        0,
    )
    .unwrap();
    (parent, store)
}

fn stage(store: &mut Store, fixture: &RepositoryFixture) -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(store.stage(&fixture.metadata(), &fixture.targets()))
}

#[test]
fn update_threshold_provision_requires_distinct_authorized_signers() {
    let fixture = RepositoryFixture::new();
    for (signers, accepted) in [
        (vec![1, 2], true),
        (vec![2, 3], true),
        (vec![1], false),
        (vec![1, 1], false),
        (vec![1, 4], false),
    ] {
        let parent = tempfile::tempdir().unwrap();
        let dir = parent.path().join("store");
        let root = fixture.threshold_root(1, [1, 2, 3], &signers);
        let result = Store::provision(&dir, &root, &digest(&root), b"initial", 1, 0);
        assert_eq!(result.is_ok(), accepted, "signers {signers:?}");
        drop(result);
        if accepted {
            let mut store = Store::open(&dir).unwrap();
            assert_eq!(store.boot().unwrap().1, 0);
        } else {
            assert!(!dir.exists());
        }
    }
}

#[test]
fn update_threshold_each_non_root_role_requires_distinct_signers() {
    for role in 0..3 {
        for denied in [vec![1], vec![1, 1], vec![1, 4]] {
            let mut fixture = RepositoryFixture::new();
            fixture.root = fixture.threshold_root(1, [1, 2, 3], &[1, 2]);
            let (_parent, mut store) = provision(&fixture);
            let sufficient: &[u8] = &[1, 2];
            let mut signers = [sufficient; 3];
            signers[role] = &denied;
            fixture.publish_threshold(signers);
            assert!(
                stage(&mut store, &fixture).is_err(),
                "role {role}, {denied:?}"
            );
            assert!(store.state.candidate.is_none());
            assert_eq!(store.state.release_floor, 0);
            let dir = store.dir.clone();
            drop(store);
            let mut store = Store::open(&dir).unwrap();
            assert_eq!(store.boot().unwrap().1, 0);
            fixture.version += 1;
            fixture.publish_threshold([&[2, 3]; 3]);
            stage(&mut store, &fixture).unwrap();
            store.recover().unwrap();
            assert!(store.state.candidate.is_none());
            assert_eq!(store.state.release_floor, 1);
        }
    }
}

#[test]
fn update_threshold_rotation_requires_both_old_and_new_quorums() {
    for (signers, accepted) in [
        (vec![1, 4, 5], false),
        (vec![1, 2, 4], false),
        (vec![1, 1, 4, 5], false),
        (vec![1, 2, 4, 4], false),
        (vec![1, 2, 4, 5], true),
    ] {
        let mut fixture = RepositoryFixture::new();
        fixture.root = fixture.threshold_root(1, [1, 2, 3], &[1, 2]);
        let (_parent, mut store) = provision(&fixture);
        fs::write(
            fixture.metadata().join("2.root.json"),
            fixture.threshold_root(2, [4, 5, 6], &signers),
        )
        .unwrap();
        fixture.publish_threshold([&[4, 5]; 3]);
        assert_eq!(stage(&mut store, &fixture).is_ok(), accepted, "{signers:?}");
        let dir = store.dir.clone();
        drop(store);
        let mut store = Store::open(&dir).unwrap();
        let root = validate_metadata(&store.state.metadata).unwrap();
        assert_eq!(root.signed.version.get(), if accepted { 2 } else { 1 });
        assert_eq!(store.state.candidate.is_some(), accepted);
        store.recover().unwrap();
        assert_eq!(store.boot().unwrap().1, 0);
    }
}
