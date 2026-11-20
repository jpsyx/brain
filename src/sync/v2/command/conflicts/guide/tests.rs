use super::*;

#[test]
fn answers_parse_to_choices() {
    assert_eq!(number("2", 3), Some(1));
    assert_eq!(number(" 1 ", 1), Some(0));
    for refused in ["0", "4", "", "two", "-1"] {
        assert_eq!(number(refused, 3), None, "{refused:?}");
    }
    assert_eq!(action("R"), Some(Action::Restore));
    assert_eq!(action("dismiss"), Some(Action::Dismiss));
    assert_eq!(action(""), Some(Action::Skip), "Enter skips");
    assert_eq!(action("q"), Some(Action::Quit));
    assert_eq!(action("x"), None);
    assert!(yes("Y") && yes("yes"));
    assert!(!yes("") && !yes("n") && !yes("yep"));
}
