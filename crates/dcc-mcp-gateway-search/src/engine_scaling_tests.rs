use uuid::Uuid;

use super::*;
use crate::fallback::{CuaRuntimeProbe, CuaRuntimeState};
use crate::record::{PrecomputedSearchFields, SearchRecord};

#[derive(Clone, Debug)]
struct IndexedRec {
    slug: String,
    tool: String,
    skill: Option<String>,
    summary: String,
    dcc: String,
    id: Uuid,
    tags: Vec<String>,
    loaded: bool,
    prep: Option<PrecomputedSearchFields>,
}

impl IndexedRec {
    #[allow(clippy::too_many_arguments)]
    fn new(
        slug: &str,
        tool: &str,
        skill: Option<&str>,
        summary: &str,
        dcc: &str,
        id: Uuid,
        tags: &[&str],
        loaded: bool,
    ) -> Self {
        let mut r = Self {
            slug: slug.to_string(),
            tool: tool.to_string(),
            skill: skill.map(str::to_string),
            summary: summary.to_string(),
            dcc: dcc.to_string(),
            id,
            tags: tags.iter().map(|t| (*t).to_string()).collect(),
            loaded,
            prep: None,
        };
        r.prep = Some(PrecomputedSearchFields::from_record(&r));
        r
    }
}

impl SearchRecord for IndexedRec {
    fn tool_slug(&self) -> &str {
        &self.slug
    }
    fn backend_tool(&self) -> &str {
        &self.tool
    }
    fn skill_name(&self) -> Option<&str> {
        self.skill.as_deref()
    }
    fn summary(&self) -> &str {
        &self.summary
    }
    fn dcc_type(&self) -> &str {
        &self.dcc
    }
    fn instance_id(&self) -> Uuid {
        self.id
    }
    fn tags(&self) -> &[String] {
        &self.tags
    }
    fn loaded(&self) -> bool {
        self.loaded
    }
    fn precomputed(&self) -> Option<&PrecomputedSearchFields> {
        self.prep.as_ref()
    }
}

struct MissingCuaProbe;
impl CuaRuntimeProbe for MissingCuaProbe {
    fn probe(&self) -> CuaRuntimeState {
        CuaRuntimeState::Missing
    }
}

fn multi_dcc_corpus() -> Vec<IndexedRec> {
    let maya_id = Uuid::from_u128(1);
    let ps_id = Uuid::from_u128(2);
    let custom_id = Uuid::from_u128(3);
    vec![
        IndexedRec::new(
            "maya.aaaa1111.create_sphere",
            "create_sphere",
            Some("maya-geometry"),
            "Create a NURBS or polygon sphere in the active Maya scene.",
            "maya",
            maya_id,
            &["geometry", "modeling"],
            true,
        ),
        IndexedRec::new(
            "maya.aaaa1111.create_cube",
            "create_cube",
            Some("maya-geometry"),
            "Create a polygon cube primitive in Maya.",
            "maya",
            maya_id,
            &["geometry", "modeling"],
            true,
        ),
        IndexedRec::new(
            "photoshop.bbbb2222.apply_color_lut",
            "apply_color_lut",
            Some("ps-color"),
            "Apply a 3D color lookup table layer in Photoshop.",
            "photoshop",
            ps_id,
            &["color", "grading"],
            true,
        ),
        IndexedRec::new(
            "photoshop.bbbb2222.export_layer_png",
            "export_layer_png",
            Some("ps-io"),
            "Export selected Photoshop layer as PNG image.",
            "photoshop",
            ps_id,
            &["export", "image"],
            false,
        ),
        IndexedRec::new(
            "customhost.cccc3333.create_rig_sphere",
            "create_rig_sphere",
            Some("rig-helpers"),
            "Create a control sphere locator in CustomHost.",
            "customhost",
            custom_id,
            &["rigging", "geometry"],
            true,
        ),
        IndexedRec::new(
            "maya.aaaa1111.export_usd_scene",
            "export_usd_scene",
            Some("maya-usd"),
            "Export the current Maya stage to USD.",
            "maya",
            maya_id,
            &["export", "usd"],
            false,
        ),
    ]
}

#[test]
fn precomputed_pagination_matches_full_sort_across_modes_and_offsets() {
    let records = multi_dcc_corpus();
    let queries = [
        SearchQuery {
            query: "create".into(),
            limit: Some(2),
            offset: Some(1),
            mode: SearchMode::Fuzzy,
            ..Default::default()
        },
        SearchQuery {
            query: "export".into(),
            limit: Some(1),
            offset: Some(1),
            mode: SearchMode::Exact,
            ..Default::default()
        },
        SearchQuery {
            query: "sphere".into(),
            skill_hint: Some("rig-helpers".into()),
            min_score: Some(10),
            limit: Some(3),
            offset: Some(0),
            mode: SearchMode::Fuzzy,
            ..Default::default()
        },
        SearchQuery {
            query: "color lut".into(),
            or_queries: vec!["export usd".into()],
            limit: Some(2),
            offset: Some(0),
            mode: SearchMode::Fuzzy,
            ..Default::default()
        },
    ];

    for query in queries {
        let mut unbounded = query.clone();
        unbounded.offset = None;
        unbounded.limit = Some(100);
        let full = search_page(&records, &unbounded);

        let paged = search_page(&records, &query);
        let off = query.offset.unwrap_or(0) as usize;
        let lim = query.limit.unwrap_or(DEFAULT_LIMIT) as usize;
        let expected_end = (off + lim).min(full.total as usize);
        let expected_slice = &full.hits[off.min(full.total as usize)..expected_end];

        assert_eq!(paged.total, full.total, "total mismatch for {query:?}");
        assert_eq!(
            paged.hits.len(),
            expected_slice.len(),
            "page len mismatch for {query:?}"
        );
        for (got, exp) in paged.hits.iter().zip(expected_slice.iter()) {
            assert_eq!(got.record.tool_slug(), exp.record.tool_slug());
            assert_eq!(got.score, exp.score);
            assert_eq!(got.rank, exp.rank);
        }
    }
}

#[test]
fn search_page_with_fallback_evaluates_cleanly_on_precomputed_multi_dcc() {
    let records = multi_dcc_corpus();
    let query = SearchQuery {
        query: "apply_color_lut".into(),
        dcc_type: Some("photoshop".into()),
        limit: Some(2),
        mode: SearchMode::Fuzzy,
        ..Default::default()
    };
    let page = search_page_with_fallback(&records, &query, &MissingCuaProbe);
    assert_eq!(page.total, 1);
    assert_eq!(page.hits[0].record.dcc_type(), "photoshop");
    assert_eq!(page.hits[0].record.backend_tool(), "apply_color_lut");
}
