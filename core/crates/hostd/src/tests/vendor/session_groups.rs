//! A group of tools that never ask, over the session tool service: listed, called and
//! pre-approved for its role alone, and bounded in its arguments.

use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::ErrorCode;
use futures::future::BoxFuture;
use futures::FutureExt;

use super::session_tools::{spec, started, Served, PID};
use super::*;
use crate::services::sessiontools::{Outcome, SessionBinding, Tool, ToolGroup};

const NAME: &str = "fugue_test_echo";

struct Echo(&'static str);

impl ToolGroup for Echo {
    fn tools(&self) -> Vec<Tool> {
        vec![Tool { name: NAME, description: "Echo".to_owned(), input_schema: r#"{"type":"object"}"# }]
    }

    fn available(&self, role: &str) -> bool {
        role == self.0
    }

    fn arguments_limit(&self, _tool: &str) -> usize {
        8
    }

    fn call<'a>(&'a self, caller: &'a SessionBinding, _tool: &'static str, arguments: Vec<u8>) -> BoxFuture<'a, Outcome> {
        let text = format!("{} {}", caller.session_id, String::from_utf8_lossy(&arguments));
        async move { Outcome { text, is_error: false } }.boxed()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_is_listed_called_and_pre_approved_for_its_role_alone() {
    for (role, has) in [("assistant", true), ("member", false)] {
        let host = Host::start().await;
        host.service.tokens().groups().add(Arc::new(Echo(role)));
        let (session, token) = started(&host, "start-1", PID).await;
        let approved = spec(&host).bridge_pre_approved;
        assert_eq!(approved.contains(&NAME.to_owned()), has, "{role}: {approved:?}");
        let served = Served::over(&host);
        served.attach(1, &token, Some(PID)).await.unwrap();
        let ctx = served.connection(1, Some(PID));
        let listed = served.tools.list_tools(ctx).unwrap().tools;
        assert_eq!(listed.iter().any(|tool| tool.name == NAME), has, "{role}");
        let call = |arguments: &str| {
            let arguments = arguments.as_bytes().to_vec();
            pb::CallToolRequest { name: NAME.to_owned(), arguments, ..Default::default() }
        };
        let answer = served.tools.call_tool(ctx, call("12345678")).await;
        match has {
            true => assert_eq!(answer.unwrap().text, format!("{session} 12345678")),
            false => assert_eq!(answer.unwrap_err().code(), ErrorCode::NotFound),
        }
        if has {
            let too_large = served.tools.call_tool(ctx, call("123456789")).await;
            assert_eq!(too_large.unwrap_err().code(), ErrorCode::InvalidArgument);
        }
    }
}
