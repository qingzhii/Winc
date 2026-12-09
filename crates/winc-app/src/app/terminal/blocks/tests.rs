//! 命令块的测试：时长与命令名的写法、重新运行命令时发给 shell 的字节。

use super::*;

#[test]
fn reruns_clear_the_line_and_press_return() {
    assert_eq!(rerun_bytes("ls -l", Modes::default()), b"\x15ls -l\r");
    let bracketed = rerun_bytes("ls", Modes(Modes::BRACKETED_PASTE));
    assert_eq!(bracketed, b"\x15\x1b[200~ls\x1b[201~\r");
}
