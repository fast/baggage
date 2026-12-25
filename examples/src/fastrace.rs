// Copyright 2026 MonoTelemetry Developers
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

//! Attach the active job fields to a fastrace span when recording is enabled.

use baggage::Baggage;
use fastrace::Span;
use fastrace::collector::Config;
use fastrace::collector::ConsoleReporter;
use fastrace::collector::SpanContext;

fn main() {
    fastrace::set_reporter(ConsoleReporter, Config::default());

    let job = Baggage::from([("job_id", "j-42"), ("queue", "imports")]);
    {
        let span = Span::root("import", SpanContext::random());
        span.add_properties(|| {
            job.iter()
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
        });
    }

    fastrace::flush();
}
