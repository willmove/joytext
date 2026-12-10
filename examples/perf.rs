use joytext::{
    search::{Matches, Query},
    storage::{self, Expected},
};
use std::{
    fs::File,
    hint::black_box,
    io::{self, BufWriter, Write},
    time::Instant,
};

fn main() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    for mib in [1, 32] {
        let path = dir.path().join(format!("log-{mib}.txt"));
        let mut file = BufWriter::new(File::create(&path)?);
        let mut bytes = 0;
        let mut row = 0;
        while bytes < mib * 1_048_576 {
            let level = if row % 64 == 0 { "WARN" } else { "INFO" };
            let record = format!("{row:08} 状态={level} 编辑器\tΔοκιμή text record 🧭\r\n");
            file.write_all(record.as_bytes())?;
            bytes += record.len();
            row += 1;
        }
        file.flush()?;
        drop(file);
        let start = Instant::now();
        let mut loaded = storage::load(&path)?;
        let open = start.elapsed();
        let doc = &mut loaded.document;
        let mut samples = Vec::new();
        for i in 0..2000usize {
            let line = i.wrapping_mul(104729) % row;
            let now = Instant::now();
            doc.move_to(doc.at_line_column(line, 12), false);
            doc.insert("字");
            doc.undo();
            samples.push(now.elapsed().as_nanos());
        }
        samples.sort_unstable();
        let start = Instant::now();
        for i in 0..100_000usize {
            black_box(doc.at_line_column(i.wrapping_mul(104729) % row, 8));
        }
        let locate = start.elapsed();
        let start = Instant::now();
        let matches = Matches::build(
            doc,
            &Query {
                pattern: "状态=(WARN|ERROR)".into(),
                regex: true,
                ..Query::default()
            },
        )
        .unwrap();
        let search = start.elapsed();
        let start = Instant::now();
        storage::save(
            &path,
            Expected::Original(loaded.fingerprint),
            &doc.snapshot(),
        )?;
        let save = start.elapsed();
        println!(
            "{bytes} bytes, {row} records | open {:.1} ms | seek+insert+undo p95 {:.2} us | 100k line lookups {:.1} ms | regex {:.1} ms ({} hits) | safe save {:.1} ms",
            open.as_secs_f64() * 1000.0,
            samples[1900] as f64 / 1000.0,
            locate.as_secs_f64() * 1000.0,
            search.as_secs_f64() * 1000.0,
            matches.len(),
            save.as_secs_f64() * 1000.0
        );
    }
    Ok(())
}
