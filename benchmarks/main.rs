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

use std::hint::black_box;
use std::time::Instant;

use baggage::Baggage;
use fastrace::local::LocalCollector;
use fastrace::local::LocalSpan;

const PLAIN: &str = "request_id=r-42,region=eu,job=import";
const WITH_PROPERTIES: &str = "request_id=r-42;source=edge,region=eu;local,job=import;queue=batch";

fn main() {
    measure("spans/static", 120_000, || {
        let request = Baggage::from([("request_id", "r-42"), ("region", "eu"), ("job", "import")]);
        let _guard = request.enter();
        collect_spans();
    });
    for (name, header) in [
        ("spans/incoming", PLAIN),
        ("spans/properties", WITH_PROPERTIES),
    ] {
        measure(name, 80_000, || {
            let request = Baggage::from_header(black_box(header));
            let _guard = request.enter();
            collect_spans();
        });
    }
    measure("span/owned", 400_000, || {
        let request = Baggage::from_header(black_box(PLAIN));
        let collector = LocalCollector::start();
        drop(LocalSpan::enter_with_local_parent("import").with_properties(|| request));
        black_box(collector.collect());
    });
    measure("forward", 400_000, || {
        let request = Baggage::from_header(black_box(WITH_PROPERTIES));
        let mut outgoing = request.clone();
        outgoing.insert("stage", "load data");
        black_box(outgoing.to_header().unwrap());
    });
}

fn collect_spans() {
    let collector = LocalCollector::start();
    for _ in 0..16 {
        drop(LocalSpan::enter_with_local_parent("batch").with_properties(Baggage::current));
    }
    black_box(collector.collect());
}

fn measure(name: &str, requests: usize, run: impl Fn()) {
    let start = Instant::now();
    for _ in 0..requests {
        run();
    }
    println!(
        "{name} {requests} requests in {} ms",
        start.elapsed().as_millis()
    );
}
