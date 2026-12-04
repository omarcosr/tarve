use super::{SetsEncoder, send_sets};
use crate::protocol::Command;
use crate::protocol::wire::{NodeHandles, decode_sets};
use rquickjs::{Array, Context, Ctx, Function, Runtime};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

/// What the window's thread reads from the frame of the lists `[ids, keys, values]` the script
/// returns, or `None` when the encoder leaves them to JS.
fn decoded(script: &str) -> Option<String> {
    decoded_in_turn(&[script]).remove(0)
}

/// `decoded` for each script in turn, through one encoder.
fn decoded_in_turn(scripts: &[&str]) -> Vec<Option<String>> {
    let runtime = Runtime::new().unwrap();
    let context = Context::full(&runtime).unwrap();
    let mut encoder = SetsEncoder::default();
    context.with(|ctx| {
        scripts
            .iter()
            .map(|script| {
                let lists: Array = ctx.eval(*script).unwrap();
                let (ids, keys, values): (Array, Array, Array) = (
                    lists.get(0).unwrap(),
                    lists.get(1).unwrap(),
                    lists.get(2).unwrap(),
                );
                let frame = encoder.encode(&ids, &keys, &values).unwrap()?;
                Some(format!("{:?}", decode(&frame)))
            })
            .collect()
    })
}

fn decode(frame: &[u8]) -> Command {
    decode_sets(frame, &mut NodeHandles::default()).unwrap()
}

fn command(json: serde_json::Value) -> String {
    format!(
        "{:?}",
        Command::from_json(json.to_string().as_bytes()).unwrap()
    )
}

const LISTS: &str = "const ids = [], keys = [], values = [];
    const add = (id, key, value) => { ids.push(id); keys.push(key); values.push(value); };";

#[test]
fn sets_read_as_the_js_encoders_frame_gives_them() {
    let script = format!(
        "{LISTS}
        add('a', 'left', 1.5); add('a', 'top', -0); add('a', 'left', 2);
        add('b', 'opacity', NaN); add('b', 'width', -Infinity); add('b', 'height', 3e9); add('b', 'flex', 0.1);
        add('c', undefined, {{ style: {{ background: '#ff0000', custom: undefined,
            nested: {{ deep: [1, undefined, () => 1, 'x', -0], skip: undefined }} }}, text: 'one' }});
        add('c', undefined, {{ style: undefined, text: 'two' }});
        add('a', 'foreground', '#FFFFFF');
        add('d', 'transform', [{{ rotate: 1.25 }}, null]); add('d', 'display', 'none');
        add('d', 'zIndex', true); add('d', 'gap', Symbol('s')); add('d', 'unknownKey', 'ü');
        add('e', undefined, {{ style: {{}}, text: undefined }});
        add('f', undefined, {{ style: undefined, text: undefined }});
        [ids, keys, values]"
    );
    let expected = command(json!({ "type": "setNodes", "nodes": [
        { "id": "a", "style": { "left": 2, "top": 0 } },
        { "id": "b", "style": { "opacity": null, "width": null, "height": 3_000_000_000_i64, "flex": 0.1 } },
        { "id": "c", "style": { "background": "#ff0000", "custom": null,
            "nested": { "deep": [1, null, null, "x", 0] } }, "text": "two" },
        { "id": "a", "style": { "foreground": "#FFFFFF" } },
        { "id": "d", "style": { "transform": [{ "rotate": 1.25 }, null], "display": "none",
            "zIndex": true, "gap": null, "unknownKey": "ü" } },
        { "id": "e", "style": {} },
        { "id": "f" },
    ] }));
    assert_eq!(decoded(&script), Some(expected));
}

#[test]
fn values_the_js_encoder_writes_its_own_way_are_left_to_it() {
    for case in [
        "[['a'], ['left'], [new Date(0)]]",
        "[['a'], ['transform'], [new Proxy({}, {})]]",
        "[['a'], ['transform'], [new (class { x = 1 })()]]",
        "[['a'], [undefined], [{ style: undefined, text: '\\ud800' }]]",
        "[['a'], [undefined], [{ style: Object.create({ inherited: 1 }), text: undefined }]]",
        "[[1], ['left'], [1]]",
        "[['a', 'b'], ['left'], [1]]",
        "(() => { const o = {}; o.self = o; return [['a'], ['transform'], [o]]; })()",
    ] {
        assert_eq!(decoded(case), None, "{case}");
    }
}

#[test]
fn an_empty_key_is_its_own_key_in_every_frame() {
    let empty = format!(
        "{LISTS} add('a', '', 1); add('b', undefined, {{ style: {{ '': 2 }}, text: undefined }});
        add('c', 'transform', {{ '': 3 }}); [ids, keys, values]"
    );
    let expected = command(json!({ "type": "setNodes", "nodes": [
        { "id": "a", "style": { "": 1 } },
        { "id": "b", "style": { "": 2 } },
        { "id": "c", "style": { "transform": { "": 3 } } },
    ] }));
    assert_eq!(decoded(&empty), Some(expected.clone()), "a fresh encoder");
    let unknown = "[['a'], ['b'], [1]]";
    assert_eq!(
        decoded_in_turn(&[unknown, &empty]),
        [
            Some(command(
                json!({ "type": "setNodes", "nodes": [{ "id": "a", "style": { "b": 1 } }] })
            )),
            Some(expected),
        ],
        "after a frame of a key outside the schema"
    );
}

/// `sendSets` as the Android host installs it, its frames kept in `sent`.
fn install_send_sets<'js>(ctx: &Ctx<'js>, sent: Rc<RefCell<Vec<Vec<u8>>>>) {
    let encoder = RefCell::new(SetsEncoder::default());
    let send = Function::new(
        ctx.clone(),
        move |ids: Array<'js>, keys: Array<'js>, values: Array<'js>| {
            send_sets(&encoder, &ids, &keys, &values, |frame| {
                sent.borrow_mut().push(frame);
                0
            })
        },
    )
    .unwrap();
    ctx.globals().set("sendSets", send).unwrap();
}

#[test]
fn sets_sent_from_a_getter_while_sets_are_read_are_left_to_js() {
    let runtime = Runtime::new().unwrap();
    let context = Context::full(&runtime).unwrap();
    let sent = Rc::new(RefCell::new(Vec::new()));
    context.with(|ctx| {
        install_send_sets(&ctx, sent.clone());
        let answers: Vec<i32> = ctx
            .eval(
                "let inner;
                const value = { get x() { inner = sendSets(['b'], ['left'], [1]); return 1; } };
                [sendSets(['a'], ['transform'], [value]), inner]",
            )
            .unwrap();
        assert_eq!(answers, [0, 1]);
    });
    let sent = sent.borrow();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        format!("{:?}", decode(&sent[0])),
        command(
            json!({ "type": "setNodes", "nodes": [{ "id": "a", "style": { "transform": { "x": 1 } } }] })
        )
    );
}
