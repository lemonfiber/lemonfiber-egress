use hyper::header::{HeaderMap, HeaderName, HeaderValue};

use super::{passed_on, upgrading, websocket};

fn fields(written: &[(&'static str, &'static str)]) -> HeaderMap {
    let mut fields = HeaderMap::new();
    for (name, value) in written {
        fields.append(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    }
    fields
}

#[test]
fn what_is_meant_for_one_connection_is_taken_out_and_nothing_else_is() {
    let rest = [
        ("authorization", "token"),
        ("cookie", "a=b"),
        ("cookie", "c=d"),
        ("proxy-authorization", "x"),
        ("trailer", "x-sum"),
        ("x-forwarded-for", "192.168.1.9"),
    ];
    let mut all = rest.to_vec();
    all.extend([
        ("connection", "keep-alive, X-Own"),
        ("connection", "x-other, not a name"),
        ("keep-alive", "timeout=5"),
        ("proxy-connection", "keep-alive"),
        ("te", "trailers"),
        ("transfer-encoding", "chunked"),
        ("upgrade", "h2c"),
        ("x-own", "1"),
        ("x-other", "2"),
    ]);
    let mut left = fields(&all);
    passed_on(&mut left);
    assert_eq!(left, fields(&rest));
}

#[test]
fn only_a_websocket_is_an_upgrade_passed_on() {
    for (written, asked) in [
        (
            vec![
                ("connection", "keep-alive, Upgrade"),
                ("upgrade", "WebSocket"),
            ],
            true,
        ),
        (vec![("connection", "upgrade"), ("upgrade", "h2c")], false),
        (
            vec![("connection", "upgrade"), ("upgrade", "websocket, h2c")],
            false,
        ),
        (vec![("upgrade", "websocket")], false),
        (vec![("connection", "upgrade")], false),
        (
            vec![
                ("connection", "upgrade"),
                ("upgrade", "websocket"),
                ("upgrade", "h2c"),
            ],
            false,
        ),
    ] {
        assert_eq!(websocket(&fields(&written)), asked, "{written:?}");
    }
    let mut made = HeaderMap::new();
    upgrading(&mut made);
    assert!(websocket(&made));
}
