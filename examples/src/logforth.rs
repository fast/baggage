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

//! Enrich each Logforth record with the active request fields at emission time.

use baggage::Baggage;
use logforth_core::LoggerBuilder;
use logforth_core::append::Stdout;
use logforth_core::context::Context;
use logforth_core::error::Error;
use logforth_core::kv::Key;
use logforth_core::kv::Value;
use logforth_core::kv::Visitor;

#[derive(Debug)]
struct RequestContext(Baggage);

impl Context for RequestContext {
    fn visit(&self, visitor: &mut dyn Visitor) -> Result<(), Error> {
        for (key, value) in &self.0 {
            visitor.visit(Key::borrowed(key).view(), Value::str(value).view())?;
        }
        Ok(())
    }
}

fn main() {
    let request = Baggage::from([("request_id", "r-42"), ("region", "eu")]);
    let logger = LoggerBuilder::new()
        .context(RequestContext(request))
        .append(Stdout::new())
        .build();
    logforth_core::info!(logger, ["rows" = 12], "query completed");
}
