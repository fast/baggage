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

//! Carry a job ID through a worker thread and forward selected fields to a downstream service.

use baggage::Baggage;
use baggage::HEADER_NAME;
use baggage::HeaderError;

fn main() -> Result<(), HeaderError> {
    let mut job = Baggage::from_headers(["job_id=abc;batch", "queue=image%20jobs"]);
    job.insert("worker", "worker-3");
    let outgoing = std::thread::spawn(move || {
        let _guard = job.enter();
        process()
    })
    .join()
    .unwrap()?;
    assert_eq!(outgoing, "job_id=abc;batch,stage=resize");
    println!("{HEADER_NAME}: {outgoing}");
    Ok(())
}

fn process() -> Result<String, HeaderError> {
    let mut next = Baggage::current();
    next.retain(|key, _| key == "job_id");
    next.insert("stage", "resize");
    next.to_header()
}
