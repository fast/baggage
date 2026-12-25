// Copyright 2026 tison <wander4096@gmail.com>
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use std::env;
use std::path::Path;
use std::process;
use std::process::Command;

fn main() {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("bench") => cargo(&["bench", "--package", "benchmarks", "--locked"]),
        Some("check") => {
            without_scope("check");
            cargo(&[
                "check",
                "--workspace",
                "--all-targets",
                "--all-features",
                "--locked",
            ]);
        }
        Some("test") => {
            without_scope("test");
            let mut cmd = Command::new("cargo");
            cmd.args(["test", "--workspace", "--all-features", "--locked"])
                .args(args);
            run(&mut cmd);
        }
        Some("lint") => {
            cargo(&["+nightly", "fmt", "--all", "--check"]);
            cargo(&[
                "+nightly",
                "clippy",
                "--workspace",
                "--all-targets",
                "--all-features",
                "--locked",
                "--",
                "-Dwarnings",
            ]);
            run(Command::new("cargo")
                .args([
                    "+nightly",
                    "doc",
                    "--package",
                    "baggage",
                    "--all-features",
                    "--no-deps",
                    "--locked",
                ])
                .env("RUSTDOCFLAGS", "-Dwarnings --cfg docsrs"));
        }
        None | Some("-h" | "--help") => println!("Usage: cargo x <check|test|lint|bench>"),
        Some(command) => {
            eprintln!("Unknown command '{command}'. Run cargo x --help for usage.");
            process::exit(2);
        }
    }
}

fn without_scope(command: &str) {
    for features in [&[][..], &["--features", "serde"]] {
        run(Command::new("cargo")
            .args([command, "--package", "baggage", "--no-default-features"])
            .args(features)
            .arg("--locked"));
    }
}

fn cargo(args: &[&str]) {
    run(Command::new("cargo").args(args));
}

fn run(command: &mut Command) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let status = command
        .current_dir(root)
        .status()
        .expect("failed to run cargo");
    if !status.success() {
        process::exit(status.code().unwrap_or(1));
    }
}
