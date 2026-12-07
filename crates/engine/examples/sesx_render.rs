use fm_studio_engine::{WavFormat, import_sesx, save_wav};
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [sesx, wav] = &args[..] else {
        eprintln!("usage: sesx_render <session.sesx> <mixdown.wav>");
        return ExitCode::FAILURE;
    };
    let imported = match import_sesx(Path::new(sesx)) {
        Ok(imported) => imported,
        Err(e) => {
            eprintln!("{sesx}: {e}");
            return ExitCode::FAILURE;
        }
    };
    for note in &imported.notes {
        eprintln!("note: {note}");
    }
    match save_wav(&imported.session, WavFormat::Float32, Path::new(wav)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{wav}: {e}");
            ExitCode::FAILURE
        }
    }
}
