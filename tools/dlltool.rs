//! Zastępuje dwa programy z MinGW linkerem LLD, który jest w zestawie Rusta. Działa zależnie od nazwy pliku:
//!
//! - `dlltool.exe` tworzy listy funkcji z bibliotek DLL. Kopia z zestawu Rusta wymaga asemblera, którego tam nie ma.
//! - `ld.exe` łączy program. Zwykły linker GNU błędnie scala kilka takich list dla tej samej biblioteki DLL,
//!   przez co program wywala się przy pierwszym wywołaniu funkcji Windows.
use std::process::{Command, exit};

fn main() {
    let lld = std::env::var("RUST_LLD").expect("RUST_LLD ustawia build.ps1");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let me = std::env::current_exe().expect("nazwa programu");
    let mut run = Command::new(lld);
    if me.file_stem().is_some_and(|n| n.eq_ignore_ascii_case("ld")) {
        run.args(["-flavor", "gnu"]);
        for arg in args {
            match arg.strip_prefix('@') {
                Some(file) => run.arg(format!("@{}", requote(file))),
                None => run.arg(arg),
            };
        }
    } else {
        let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
        let (Some(def), Some(out), Some(dll)) = (value("-d"), value("-l"), value("-D")) else {
            eprintln!("dlltool: nieznane argumenty: {args:?}");
            exit(1);
        };
        // Rust podaje nazwę DLL osobno, a LLD czyta ją z pierwszej linii listy.
        let list = std::fs::read_to_string(&def).expect("lista funkcji");
        let full = format!("{def}.lld.def");
        std::fs::write(&full, format!("LIBRARY \"{dll}\"\n{list}")).expect("zapis listy funkcji");
        run.args(["-flavor", "link", "/lib", "/nologo", "/machine:x64"]);
        run.arg(format!("/def:{full}")).arg(format!("/out:{out}"));
    }
    exit(run.status().ok().and_then(|s| s.code()).unwrap_or(1));
}

/// Długą listę argumentów gcc podaje w pliku i zapisuje po uniksowemu, np. `Zmiana\ okien`.
/// LLD czyta takie pliki po windowsowemu, więc każdy argument zapisujemy od nowa w cudzysłowie.
fn requote(file: &str) -> String {
    let text = std::fs::read_to_string(file).expect("plik z argumentami");
    let (mut out, mut word, mut quote, mut open) = (String::new(), String::new(), None, false);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if quote != Some('\'') => word.extend(chars.next()),
            '"' | '\'' if quote.is_none() => quote = Some(c),
            c if quote == Some(c) => quote = None,
            c if c.is_whitespace() && quote.is_none() => {
                if open {
                    out += &format!("\"{word}\"\n");
                }
                word.clear();
                open = false;
                continue;
            }
            c => word.push(c),
        }
        open = true;
    }
    if open {
        out += &format!("\"{word}\"\n");
    }
    let new = format!("{file}.lld");
    std::fs::write(&new, out).expect("zapis argumentów");
    new
}