//! sigmaos-jupyter — SigmaOS Jupyter kernel/session manager CLI
#![forbid(unsafe_code)]
//! Backed by `sigmaos_jupyter::JupyterManager`.
//! Kernels + sessions persist as JSON under `$XDG_STATE_HOME/sigmaos/jupyter.json`.

use serde::{Deserialize, Serialize};
use sigmaos_jupyter::{JupyterKernel, JupyterManager, JupyterSession, KernelLanguage};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::exit;

#[derive(Serialize, Deserialize, Default)]
struct State {
    kernels: Vec<JupyterKernel>,
    sessions: Vec<JupyterSession>,
}

fn state_path() -> PathBuf {
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let mut p = env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/tmp"));
            p.push(".local/state");
            p
        });
    base.join("sigmaos/jupyter.json")
}

fn load() -> State {
    fs::read_to_string(state_path())
        .ok()
        .and_then(|t| serde_json::from_str::<State>(&t).ok())
        .unwrap_or_default()
}

fn save(s: &State) -> Result<(), String> {
    let path = state_path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn manager(s: &State) -> Result<JupyterManager, String> {
    let mut m = JupyterManager::new();
    for k in &s.kernels {
        let mut k2 = k.clone();
        m.start_kernel(k2.clone()).map_err(|e| e.to_string())?;
        // restore execution count/state via direct field mutation not possible; kernel clone keeps fields
        let _ = &mut k2;
    }
    for sess in &s.sessions {
        m.create_session(sess.clone()).map_err(|e| e.to_string())?;
    }
    Ok(m)
}

fn parse_lang(s: &str) -> Result<KernelLanguage, String> {
    match s.to_lowercase().as_str() {
        "python" | "python3" => Ok(KernelLanguage::Python),
        "r" | "rlang" => Ok(KernelLanguage::R),
        "julia" => Ok(KernelLanguage::Julia),
        "rust" => Ok(KernelLanguage::Rust),
        "javascript" | "js" | "node" => Ok(KernelLanguage::JavaScript),
        other => Err(format!("unknown language '{other}'")),
    }
}

fn usage() -> ! {
    eprintln!("usage: sigmaos-jupyter <command> [args]");
    eprintln!("commands:");
    eprintln!("  kernel add <id> <name> <language>");
    eprintln!("  kernel exec <id>               execute one cell on a kernel");
    eprintln!("  kernel shutdown <id>");
    eprintln!("  kernels");
    eprintln!("  session add <id> <notebook> <kernel-id>");
    eprintln!("  sessions                       active session count");
    exit(2);
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() < 2 {
        usage();
    }
    let mut state = load();
    let result: Result<(), String> = (|| {
        match (args[0].as_str(), args[1].as_str()) {
            ("kernel", "add") => {
                if args.len() != 5 {
                    return Err("usage: sigmaos-jupyter kernel add <id> <name> <language>".into());
                }
                let k = JupyterKernel::new(&args[2], &args[3], parse_lang(&args[4])?);
                manager(&state)?
                    .start_kernel(k.clone())
                    .map_err(|e| e.to_string())?;
                state.kernels.retain(|x| x.kernel_id != k.kernel_id);
                state.kernels.push(k);
                save(&state)?;
                println!("kernel '{}' started", args[2]);
            }
            ("kernel", "exec") => {
                if args.len() != 3 {
                    return Err("usage: sigmaos-jupyter kernel exec <id>".into());
                }
                let mut m = manager(&state)?;
                // get mutable kernel via kernels map is private; emulate exec via clone+restart
                let k = m.get_kernel(&args[2]).map_err(|e| e.to_string())?.clone();
                let mut k2 = k.clone();
                let count = k2.execute().map_err(|e| e.to_string())?;
                // replace stored kernel with updated clone
                if let Some(slot) = state.kernels.iter_mut().find(|x| x.kernel_id == args[2]) {
                    *slot = k2.clone();
                }
                // rebuild manager state isn't needed further
                let _ = &mut m;
                save(&state)?;
                println!("execution_count={count}");
            }
            ("kernel", "shutdown") => {
                if args.len() != 3 {
                    return Err("usage: sigmaos-jupyter kernel shutdown <id>".into());
                }
                state.kernels.retain(|k| k.kernel_id != args[2]);
                state.sessions.retain(|s| s.kernel_id != args[2]);
                save(&state)?;
                println!("kernel '{}' shut down", args[2]);
            }
            ("kernels", _) => {
                let m = manager(&state)?;
                for k in m.list_kernels() {
                    println!(
                        "{} [{}] {} {:?} exec={}",
                        k.kernel_id,
                        format!("{:?}", k.language),
                        k.name,
                        k.state,
                        k.execution_count
                    );
                }
            }
            ("session", "add") => {
                if args.len() != 5 {
                    return Err(
                        "usage: sigmaos-jupyter session add <id> <notebook> <kernel-id>".into(),
                    );
                }
                let s = JupyterSession {
                    session_id: args[2].clone(),
                    notebook_path: args[3].clone(),
                    kernel_id: args[4].clone(),
                };
                manager(&state)?
                    .create_session(s.clone())
                    .map_err(|e| e.to_string())?;
                state.sessions.retain(|x| x.session_id != s.session_id);
                state.sessions.push(s);
                save(&state)?;
                println!("session '{}' created", args[2]);
            }
            ("sessions", _) => {
                let m = manager(&state)?;
                println!("active sessions: {}", m.active_sessions());
            }
            (other, _) => return Err(format!("unknown command: {other}")),
        }
        Ok(())
    })();
    match result {
        Ok(()) => {}
        Err(e) => {
            eprintln!("sigmaos-jupyter: {e}");
            if e.starts_with("unknown command") {
                usage();
            }
            exit(1);
        }
    }
}
