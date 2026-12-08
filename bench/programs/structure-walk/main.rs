// structure-walk: validate records by walking their fields and applying the
// rules attached to each field.
//
// Ported from main.hd. Rust has no compile-time structure reflection, so the
// port writes out what hd generates for `impl Validate for Signup by
// Structure`: a `walk` that visits each field with its static field record,
// whose facts are a list of type-erased rules (`dyn Any`, as hd's
// `*dyn Inspectable`) that `Facts::find` downcasts by type at run time.
// The walker's `member` is bound by `ApplyFacts` in the trait itself, since
// Rust cannot let an impl narrow a method's bound as hd's walker does. A
// value is validated through a reference, where main.hd copies it, and the
// context lives on the stack, where main.hd boxes it.

use std::any::Any;

type Fact = &'static (dyn Any + Send + Sync);

/// The rules attached to one field.
#[derive(Clone, Copy)]
struct Facts {
    items: &'static [Fact],
}

impl Facts {
    /// The fact whose concrete type is `F`, if any.
    fn find<F: Any>(self) -> Option<&'static F> {
        self.items.iter().find_map(|item| item.downcast_ref::<F>())
    }
}

/// What the walk tells a walker about one field.
struct FieldInfo {
    #[allow(dead_code)]
    name: &'static str,
    facts: Facts,
}

trait Rule<F> {
    fn apply(&self, value: &F, context: &mut ValidationContext);
}

struct ValidationContext {
    errors: usize,
}

impl ValidationContext {
    fn reject(&mut self) {
        self.errors += 1;
    }
}

struct Length {
    minimum: usize,
    maximum: usize,
}

impl Rule<String> for Length {
    fn apply(&self, value: &String, context: &mut ValidationContext) {
        let size = value.len();
        if size < self.minimum || size > self.maximum {
            context.reject();
        }
    }
}

struct Prefix {
    text: &'static str,
}

impl Rule<String> for Prefix {
    fn apply(&self, value: &String, context: &mut ValidationContext) {
        if !value.starts_with(self.text) {
            context.reject();
        }
    }
}

struct Contains {
    text: &'static str,
}

impl Rule<String> for Contains {
    fn apply(&self, value: &String, context: &mut ValidationContext) {
        if !value.contains(self.text) {
            context.reject();
        }
    }
}

struct Excludes {
    text: &'static str,
}

impl Rule<String> for Excludes {
    fn apply(&self, value: &String, context: &mut ValidationContext) {
        if value.contains(self.text) {
            context.reject();
        }
    }
}

struct MinU8 {
    value: u8,
}

impl Rule<u8> for MinU8 {
    fn apply(&self, value: &u8, context: &mut ValidationContext) {
        if *value < self.value {
            context.reject();
        }
    }
}

struct MaxU8 {
    value: u8,
}

impl Rule<u8> for MaxU8 {
    fn apply(&self, value: &u8, context: &mut ValidationContext) {
        if *value > self.value {
            context.reject();
        }
    }
}

trait ApplyFacts {
    fn apply_facts(&self, facts: Facts, context: &mut ValidationContext);
}

impl ApplyFacts for String {
    fn apply_facts(&self, facts: Facts, context: &mut ValidationContext) {
        if let Some(rule) = facts.find::<Length>() {
            rule.apply(self, context);
        }
        if let Some(rule) = facts.find::<Prefix>() {
            rule.apply(self, context);
        }
        if let Some(rule) = facts.find::<Contains>() {
            rule.apply(self, context);
        }
        if let Some(rule) = facts.find::<Excludes>() {
            rule.apply(self, context);
        }
    }
}

impl ApplyFacts for u8 {
    fn apply_facts(&self, facts: Facts, context: &mut ValidationContext) {
        if let Some(rule) = facts.find::<MinU8>() {
            rule.apply(self, context);
        }
        if let Some(rule) = facts.find::<MaxU8>() {
            rule.apply(self, context);
        }
    }
}

/// The protocol that walks a value field by field.
trait Walker {
    type Error;
    fn member<F: ApplyFacts>(&mut self, field: &FieldInfo, value: &F) -> Result<(), Self::Error>;
}

/// A type whose fields a walker can visit, with their facts.
trait Structure {
    fn walk<W: Walker>(&self, walker: &mut W) -> Result<(), W::Error>;
}

struct ValidationWalker<'a> {
    context: &'a mut ValidationContext,
}

impl Walker for ValidationWalker<'_> {
    type Error = std::convert::Infallible;
    fn member<F: ApplyFacts>(&mut self, field: &FieldInfo, value: &F) -> Result<(), Self::Error> {
        value.apply_facts(field.facts, self.context);
        Ok(())
    }
}

trait Validate {
    fn validate(&self) -> usize;
}

impl<T: Structure> Validate for T {
    fn validate(&self) -> usize {
        let mut context = ValidationContext { errors: 0 };
        let mut walker = ValidationWalker {
            context: &mut context,
        };
        let _ = self.walk(&mut walker);
        context.errors
    }
}

struct Signup {
    username: String,
    email: String,
    password: String,
    age: u8,
}

static SIGNUP_FIELDS: [FieldInfo; 4] = [
    FieldInfo {
        name: "username",
        facts: Facts {
            items: &[
                &Length {
                    minimum: 3,
                    maximum: 40,
                },
                &Prefix { text: "user_" },
                &Excludes { text: "admin" },
            ],
        },
    },
    FieldInfo {
        name: "email",
        facts: Facts {
            items: &[
                &Length {
                    minimum: 5,
                    maximum: 120,
                },
                &Contains { text: "@" },
            ],
        },
    },
    FieldInfo {
        name: "password",
        facts: Facts {
            items: &[&Length {
                minimum: 12,
                maximum: 256,
            }],
        },
    },
    FieldInfo {
        name: "age",
        facts: Facts {
            items: &[&MinU8 { value: 18 }, &MaxU8 { value: 130 }],
        },
    },
];

impl Structure for Signup {
    fn walk<W: Walker>(&self, walker: &mut W) -> Result<(), W::Error> {
        walker.member(&SIGNUP_FIELDS[0], &self.username)?;
        walker.member(&SIGNUP_FIELDS[1], &self.email)?;
        walker.member(&SIGNUP_FIELDS[2], &self.password)?;
        walker.member(&SIGNUP_FIELDS[3], &self.age)
    }
}

fn validate(value: &Signup) -> usize {
    value.validate()
}

fn main() {
    let values = [
        Signup {
            username: "user_alice".into(),
            email: "alice@example.com".into(),
            password: "correct-horse-battery".into(),
            age: 42,
        },
        Signup {
            username: "x".into(),
            email: "missing-at".into(),
            password: "short".into(),
            age: 12,
        },
        Signup {
            username: "user_admin".into(),
            email: "@x".into(),
            password: "long-enough-password".into(),
            age: 200,
        },
        Signup {
            username: "guest_user".into(),
            email: "guest@example.com".into(),
            password: "another-long-password".into(),
            age: 18,
        },
    ];
    let controls = [
        validate(&values[0]),
        validate(&values[1]),
        validate(&values[2]),
        validate(&values[3]),
    ];
    if controls != [0, 5, 3, 1] {
        panic!("validation controls disagree");
    }
    let mut checksum = 0;
    for _ in 0..87_500 {
        checksum += validate(&values[0]);
        checksum += validate(&values[1]);
        checksum += validate(&values[2]);
        checksum += validate(&values[3]);
    }
    println!("{checksum}");
}
