//! A contract of every value form, for this crate's own tests and for those
//! that run the hd generators on it.

use super::{Contract, Field, Identity, Interface, Method, Value, Variant};

pub fn params(values: Vec<Value>) -> Vec<Field> {
    values
        .into_iter()
        .enumerate()
        .map(|(n, value)| Field {
            name: format!("p{n}"),
            value,
        })
        .collect()
}

/// `enum Tree: Leaf | Node(kids: List[kid])`.
pub fn tree(kid: Value) -> Value {
    Value::Enum(
        "Sample".into(),
        vec![
            Variant {
                name: "Leaf".into(),
                fields: vec![],
            },
            Variant {
                name: "Node".into(),
                fields: vec![Field {
                    name: "kids".into(),
                    value: Value::List(Box::new(kid)),
                }],
            },
        ],
    )
}

pub fn sample() -> Contract {
    Contract {
        interfaces: vec![
            Interface {
                identity: Identity {
                    package: "example.org/ui".into(),
                    version: "1.2.3".into(),
                    trait_path: "screen.Surface".into(),
                },
                module: "hd:pkg:surface".into(),
                selectors: vec!["pkg.screen.Surface".into()],
                handle: false,
                methods: vec![Method {
                    name: "draw".into(),
                    member: "draw".into(),
                    params: params(vec![
                        Value::Bool,
                        Value::Char,
                        Value::Int {
                            bits: 64,
                            signed: true,
                        },
                        Value::Int {
                            bits: 8,
                            signed: false,
                        },
                        Value::F32,
                        Value::F64,
                        Value::String,
                        Value::Bytes,
                        Value::List(Box::new(Value::String)),
                        Value::Option(Box::new(Value::Json)),
                        Value::Tuple(vec![
                            Value::Void,
                            Value::Int {
                                bits: 32,
                                signed: false,
                            },
                        ]),
                        Value::Record(
                            "Sample".into(),
                            vec![Field {
                                name: "text".into(),
                                value: Value::String,
                            }],
                        ),
                        Value::Enum(
                            "Sample".into(),
                            vec![Variant {
                                name: "Click".into(),
                                fields: vec![Field {
                                    name: "node".into(),
                                    value: Value::Int {
                                        bits: 64,
                                        signed: false,
                                    },
                                }],
                            }],
                        ),
                        Value::Rec(0, Box::new(tree(Value::Ref(0)))),
                    ]),
                    result: Value::Result(
                        Box::new(Value::Handle("hd:pkg:events".into())),
                        Box::new(Value::String),
                    ),
                    suspends: true,
                }],
            },
            Interface {
                identity: Identity {
                    package: "example.org/ui".into(),
                    version: "1.2.3".into(),
                    trait_path: "screen.Events".into(),
                },
                module: "hd:pkg:events".into(),
                selectors: Vec::new(),
                handle: true,
                methods: vec![Method {
                    name: "close".into(),
                    member: "close".into(),
                    params: vec![],
                    result: Value::Void,
                    suspends: false,
                }],
            },
        ],
    }
}
