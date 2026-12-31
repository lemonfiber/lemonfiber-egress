use lemonfiber_far::wire::Runs;

use super::Joining;
use crate::line::fixtures::{Kept, Tested, Written};

fn code() -> String {
    format!(
        "192.0.2.4:8921,{},localhost:8096,{}",
        "a".repeat(64),
        "b".repeat(32)
    )
}

fn read(handed: &[&str]) -> Result<Joining, String> {
    let handed: Vec<String> = handed.iter().map(|word| (*word).to_owned()).collect();
    Joining::read(&handed)
}

#[test]
fn it_is_handed_one_code_and_when_it_runs() -> Tested {
    assert_eq!(read(&[&code()])?.runs, Runs::Always);
    assert_eq!(read(&["--signed-in", &code()])?.runs, Runs::SignedIn);
    for handed in [&[][..], &["--other", &code()], &[&code(), &code()]] {
        assert!(read(handed).is_err());
    }
    let refused = read(&["b".repeat(32).as_str()]).err().unwrap_or_default();
    assert_eq!(refused, "the code is not whole");
    Ok(())
}

#[test]
fn a_key_is_kept_where_it_is_told_to_or_it_does_not_start() -> Tested {
    let written = Written::new()?;
    let beside = written.file.with_file_name("key");
    let joining = read(&[&code()])?;
    assert!(joining.called(&beside, Kept::default().saying()).is_ok());
    assert!(beside.join("joined.json").is_file());
    let refused = joining
        .called(&written.file, Kept::default().saying())
        .err()
        .unwrap_or_default();
    assert!(refused.contains("no key can be kept"), "{refused}");
    Ok(())
}
