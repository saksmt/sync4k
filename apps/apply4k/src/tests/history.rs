use crate::history::History;
use crate::package_path::{ResolvedPath, ResolvedPathElement};

#[test]
fn test_history() {
    let history = History::<()>::new_internal();
    let path1 = ResolvedPath(vec![ResolvedPathElement("a".to_string())]);
    let path1_1 = ResolvedPath(vec![
        ResolvedPathElement("a".to_string()),
        ResolvedPathElement("b".to_string()),
    ]);
    let path2 = ResolvedPath(vec![ResolvedPathElement("c".to_string())]);

    history.add(path1.clone(), ());
    history.add(path1_1.clone(), ());
    history.add(path2.clone(), ());

    let all_a = history.get_all(&path1);
    assert_eq!(all_a.count(), 2);

    let all_c = history.get_all(&path2);
    assert_eq!(all_c.count(), 1);

    let path_non_existent = ResolvedPath(vec![ResolvedPathElement("d".to_string())]);
    let all_d = history.get_all(&path_non_existent);
    assert_eq!(all_d.count(), 0);
}
