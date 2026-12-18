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

use baggage::Baggage;
use baggage::Property;

#[test]
fn editing_a_snapshot_keeps_the_source_and_unrelated_metadata_intact() {
    let source = Baggage::from_header("region=fr;origin=edge,id=r1;opaque,debug=yes");
    let mut child = source.clone();
    assert_eq!(child.insert("id", "r2").as_deref(), Some("r1"));
    assert_eq!(child.remove("debug").as_deref(), Some("yes"));
    child.extend([("stage", "read"), ("stage", "write")]);

    assert_eq!(
        source.to_header().unwrap(),
        "region=fr;origin=edge,id=r1;opaque,debug=yes"
    );
    assert_eq!(
        child.to_header().unwrap(),
        "region=fr;origin=edge,id=r2,stage=write"
    );
    child.retain(|key, _| key == "region");
    assert_eq!(
        child.properties("region").unwrap(),
        [Property::new("origin", "edge")]
    );
}

#[test]
fn borrowed_and_owned_pairs_exclude_properties_and_agree_on_order() {
    let bag = Baggage::from_header("env=prod;source=edge,Env=dev,env=stage;internal");
    let borrowed: Vec<_> = bag.iter().collect();
    assert_eq!(borrowed, [("env", "stage"), ("Env", "dev")]);
    let owned: Vec<_> = bag.clone().into_iter().collect();
    assert!(
        owned
            .iter()
            .map(|(k, v)| (k.as_ref(), v.as_ref()))
            .eq(borrowed)
    );
    assert_eq!(bag.to_header().unwrap(), "env=stage;internal,Env=dev");
    assert!(bag.into_iter().eq(owned));
}
