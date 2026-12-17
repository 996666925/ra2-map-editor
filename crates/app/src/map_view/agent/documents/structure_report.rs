//! Read immutable structural impact metadata without consulting or changing the live map.
use super::*;

const MAX_RESPONSE_BYTES: usize = 16384;

impl Documents {
    pub fn structure_report(&self, call: &Call) -> Result<Value> {
        let request: StructureReport = serde_json::from_value(call.arguments.clone())?;
        ensure!(request.generation == 1, "Candidate generation mismatch");
        ensure!(
            !request.plan_id.is_empty() && request.plan_id.len() <= 256,
            "Invalid structure plan identity"
        );
        ensure!(
            (4..=8192).contains(&request.limit),
            "Structure report limit must be 4..8192 UTF8 bytes"
        );
        let plan = self
            .plans
            .iter()
            .find(|plan| plan.id == request.plan_id && plan.request.client == call.client)
            .context("Structure plan expired or belongs to another client")?;
        let structure = plan.structure.as_ref().context(
            "No retained structure report; poll edit_status until structural planning completes",
        )?;
        let (text, digest, count) = structure.report();
        page(&request, plan.status, text, digest, count)
    }
}

fn page(
    request: &StructureReport,
    status: &str,
    text: &str,
    digest: &str,
    affected_total: usize,
) -> Result<Value> {
    let start =
        usize::try_from(request.offset).context("Structure report offset is out of range")?;
    ensure!(
        start <= text.len() && text.is_char_boundary(start),
        "Structure report offset must be a UTF8 boundary within the report"
    );
    let mut end = start
        .saturating_add(usize::from(request.limit))
        .min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    loop {
        let response = json!({
            "plan_id":request.plan_id,"generation":1,"candidate_status":status,
            "source":"retained_structure_affected","effect":"read_only",
            "encoding":"json_array_utf8_chunks","affected_total":affected_total,
            "report_sha256":digest,"max_response_utf8_bytes":MAX_RESPONSE_BYTES,
            "page":{"offset":start,"offset_units":"utf8_bytes","text":&text[start..end],
                "utf8_bytes":end-start,"total_utf8_bytes":text.len(),
                "next_offset":(end<text.len()).then_some(end)}
        });
        if serde_json::to_vec(&response)?.len() <= MAX_RESPONSE_BYTES {
            ensure!(
                end > start || start == text.len(),
                "Structure report page made no progress"
            );
            return Ok(response);
        }
        ensure!(
            end > start,
            "Structure report metadata exceeds the response budget"
        );
        end = start + (end - start) / 2;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structural_report_pages_reassemble_every_impact_with_utf8_and_byte_budget() {
        let impacts: Vec<_> = (0..257).map(|index| json!({
            "source":format!("航点🗺/{index}/{}", "\\\"\n".repeat(if index==128 {1024} else {1})),
            "cell":[index,index+1], "blocking":index%2==0,
        })).collect();
        let text = serde_json::to_string(&impacts).unwrap();
        let digest = vera20k_core::util::sha256::sha256_hex(text.as_bytes());
        for limit in [4, 127, 4096, 8192] {
            let mut request = StructureReport {
                plan_id: "structure-plan".into(),
                generation: 1,
                offset: 0,
                limit,
            };
            let mut recovered = String::new();
            loop {
                let result = page(&request, "blocked", &text, &digest, impacts.len()).unwrap();
                assert!(serde_json::to_vec(&result).unwrap().len() <= MAX_RESPONSE_BYTES);
                assert_eq!(result["affected_total"], 257);
                assert_eq!(result["report_sha256"], digest);
                let chunk = result["page"]["text"].as_str().unwrap();
                assert!(chunk.len() <= usize::from(limit));
                assert_eq!(request.offset as usize, recovered.len());
                recovered.push_str(chunk);
                let Some(next) = result["page"]["next_offset"].as_u64() else {
                    break;
                };
                assert!(next > request.offset);
                request.offset = next;
            }
            assert_eq!(recovered, text);
            assert_eq!(
                serde_json::from_str::<Value>(&recovered).unwrap(),
                json!(impacts)
            );
            assert_eq!(
                vera20k_core::util::sha256::sha256_hex(recovered.as_bytes()),
                digest
            );
        }
    }

    #[test]
    fn structural_report_limits_the_serialized_envelope_with_heavily_escaped_sources() {
        let text = serde_json::to_string(&json!([{"source":"\"".repeat(20000)}])).unwrap();
        let request = StructureReport {
            plan_id: "structure-plan".into(),
            generation: 1,
            offset: 0,
            limit: 8192,
        };
        let response = page(&request, "ready", &text, "digest", 1).unwrap();
        assert!(response["page"]["utf8_bytes"].as_u64().unwrap() < 8192);
        assert!(serde_json::to_vec(&response).unwrap().len() <= MAX_RESPONSE_BYTES);
        assert!(response["page"]["next_offset"].as_u64().unwrap() > 0);
    }

    #[test]
    fn structural_report_rejects_out_of_bounds_and_non_boundary_offsets() {
        let mut request = StructureReport {
            plan_id: "plan".into(),
            generation: 1,
            offset: 1,
            limit: 4,
        };
        assert!(page(&request, "ready", "航点", "digest", 1).is_err());
        request.offset = u64::MAX;
        assert!(page(&request, "ready", "航点", "digest", 1).is_err());
        request.offset = "航点".len() as u64;
        let end = page(&request, "ready", "航点", "digest", 1).unwrap();
        assert_eq!(end["page"]["text"], "");
        assert!(end["page"]["next_offset"].is_null());
        request.offset = 0;
        let empty = page(&request, "ready", "[]", "digest", 0).unwrap();
        assert_eq!(empty["affected_total"], 0);
        assert_eq!(empty["page"]["text"], "[]");
        assert!(empty["page"]["next_offset"].is_null());
    }
}
