//! proc_cwd: the working folder of a running process (here, this test's own).
#![cfg(unix)]

use super::proc_cwd;

#[test]
fn proc_cwd_reads_a_running_process_folder() {
    let want = std::fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
    let got = proc_cwd(std::process::id() as i32).expect("proc_cwd found no folder");
    assert_eq!(std::fs::canonicalize(got).unwrap(), want);
}

#[test]
fn proc_cwd_of_a_missing_process_is_none() {
    assert_eq!(proc_cwd(i32::MAX), None);
}
