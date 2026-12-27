//! The checker's cost grows in step with the program (#1531), and that of a
//! test program's build with its modules (#2063): each shape runs at two sizes,
//! and the instructions the stages ran (`stage_fuel`) may grow by a quarter
//! more than the size does. The fuel of the shape at size 2 is taken off first:
//! it is what a stage costs to start.
//!
//! A stage's heap is walked for cycles when it has doubled, so at some sizes
//! and not at others: about 2 % of what a small shape costs, and more than a
//! few units do. A shape over the limit is therefore measured again at twice
//! the sizes, up to [`MOST`] times: there that walk counts for less, and a cost
//! that grows faster than the size for more.
//!
//! The count belongs to the process, so one thread checks the shapes in turn.
//! These checks run the shapes whose names hold a `NAME`, or all of them:
//! `cargo test -p hd_command --features stage-conformance
//! --test checker_work -- NAME...`

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use hd_cache::{CacheStore, EntryKind, MemoryStore};
use hd_driver::{Goal, Output, Packages, build_packages};
use hd_project::{MemorySources, SourceSet};
use hd_testkit::programs::{self as p, Holds};

/// What a program's check reports.
#[derive(Clone, Copy)]
enum Says {
    Nothing,
    /// These codes, whatever the size.
    Codes(&'static [&'static str]),
    /// This code, once for each unit of the size.
    Each(&'static str),
    /// Any number of this code.
    Any(&'static str),
    /// Warnings at most.
    NoError,
}
use Says::{Any, Codes, Each, NoError, Nothing};

struct Shape {
    name: &'static str,
    source: fn(usize) -> MemorySources,
    small: usize,
    large: usize,
    says: Says,
    /// The power of the size that the cost may grow with.
    power: i32,
    what: What,
}

/// What is measured.
#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Check,
    /// A check with the linter, whose findings are not held to anything.
    Lint,
    /// A build of the test program.
    Tests,
}

/// The size whose cost is taken off the others.
const LEAST: usize = 2;

/// How many times its sizes a shape over the limit is measured at, at most.
const MOST: usize = 16;

/// `shapes!(name small..large says: |n| text)`.
macro_rules! shapes {
    ($($name:ident $small:literal..$large:literal $says:expr, |$n:ident| $text:expr;)*) => {
        [$(Shape {
            name: stringify!($name),
            source: |$n| one_file(&$text),
            small: $small,
            large: $large,
            says: $says,
            power: 1,
            what: What::Check,
        }),*]
    };
}

fn one_file(text: &str) -> MemorySources {
    let mut src = MemorySources::default();
    src.insert("main.hd", text);
    src
}

#[rustfmt::skip]
fn shapes() -> Vec<Shape> {
    let mut all = Vec::from(shapes![
        // Bodies whose headers wait for other bodies.
        nested_functions_with_a_row 5..20 Nothing, |n| p::nested(n);
        nested_generic_functions 5..20 Nothing, |n| p::nested_generic(n);
        wide_functions_with_a_row 100..400 Nothing, |n| p::wide(n);
        ring_of_function_values 100..400 Nothing, |n| p::ring(n);
        omitted_results 250..1000 NoError, |n| p::omitted_result_chain(n, false, false);
        omitted_results_from_main 250..1000 NoError, |n| p::omitted_result_chain(n, true, false);
        omitted_results_reading_a_binding 250..1000 NoError, |n| p::omitted_result_chain(n, false, true);
        omitted_results_in_a_cycle 250..1000 Codes(&["recursive-function-needs-result-type"]), |n| p::omitted_result_cycle(n);
        omitted_results_reading_a_later_binding 250..1000 Codes(&["top-level-read-before-initialization"]), |n| p::omitted_result_chain_reading_later_top(n);
        omitted_results_naming_a_later_binding 250..1000 Nothing, |n| p::omitted_result_chain_naming_later_top(n);
        inferred_results_and_rows 100..400 NoError, |n| p::inferred_chain(n);
        rows_in_a_ring 250..1000 Nothing, |n| p::row_ring(n);
        rows_through_a_hub 250..1000 Nothing, |n| p::row_hub(n);
        rows_in_a_call_cycle 100..400 Nothing, |n| p::call_cycle(n, 1);
        rows_in_a_wide_call_cycle 100..400 Nothing, |n| p::call_cycle(n, 20);
        rows_callee_first 100..400 Nothing, |n| p::call_cycle_rev(n, 1);
        rows_callee_first_wide 100..400 Nothing, |n| p::call_cycle_rev(n, 20);
        same_named_methods 250..1000 Nothing, |n| p::same_named_methods(n);
        // Types.
        generic_alias_chain 20..80 Nothing, |n| p::param_alias_chain(n);
        bounded_alias_chain 20..80 Codes(&["unsatisfied-trait-bound"]), |n| format!("{}fn bad(x: A{n}[i32]) -> void: pass\n", p::param_alias_chain(n));
        concrete_alias_chain 20..80 Nothing, |n| format!("{}struct Src: pass\n\nimpl Source for Src:\n    type Item = i32\n\nfn concrete(x: A{n}[Src]) -> void: pass\n", p::param_alias_chain(n));
        alias_chain_past_the_depth 2000..8000 Any("type-too-large"), |n| p::alias_chain(n, false);
        public_alias_chain_past_the_depth 2000..8000 Any("type-too-large"), |n| p::alias_chain(n, true);
        struct_chain 500..2000 Nothing, |n| p::struct_chain(n);
        generic_struct_chain 250..1000 NoError, |n| p::generic_chain(n);
        users_of_a_growing_struct 25..100 Codes(&["recursive-value-type"]), |n| p::growing_users(n);
        generic_calls_on_a_growing_struct 100..400 Codes(&["recursive-value-type"]), |n| p::growing_generic_calls(n);
        ring_of_growing_structs 100..400 Codes(&["recursive-value-type"]), |n| p::growing_ring(n);
        struct_ring 200..800 Codes(&["recursive-value-type"]), |n| p::struct_ring(n);
        chain_of_moved_structs 50..200 NoError, |n| p::declaration_chain(n, false);
        chain_of_moved_newtypes 50..200 NoError, |n| p::declaration_chain(n, true);
        struct_chain_into_a_ring 200..800 Codes(&["recursive-value-type"]), |n| p::chain_into_ring(n);
        comb_of_struct_rings 200..800 Each("recursive-value-type"), |n| p::ring_comb(n);
        doubled_references 20..80 Codes(&["type-too-large"]), |n| p::doubled_references(n);
        chain_of_list_types 20..80 Nothing, |n| p::doubled_types(false, n);
        doubled_tuple_of_open_literals 20..80 Nothing, |n| p::doubled_types(true, n);
        doubled_tuple_through_a_generic_call 20..80 Nothing, |n| p::passed_doubled("generic", n);
        doubled_tuple_through_aliases 20..80 Nothing, |n| p::passed_doubled("alias", n);
        doubled_projection_passed_on 20..80 Nothing, |n| p::passed_doubled("projection", n);
        doubled_parameter_passed_on 20..80 Nothing, |n| p::passed_doubled("param", n);
        doubled_struct_at_a_wire_bound 20..80 Nothing, |n| p::marker_doubled(false, n);
        doubled_struct_at_a_marker_bound 20..80 Nothing, |n| p::marker_doubled(true, n);
        generic_nest 7..28 NoError, |n| p::generic_nest(n);
        generic_nest_of_a_parameter 7..28 NoError, |n| p::generic_nest_in_generic(n);
        generic_nest_of_nine_parameters 7..28 NoError, |n| p::wide_generic_nest(n);
        blocked_tuple_aliases 20..80 NoError, |n| p::blocked_tuple_aliases(n);
        variants_with_shared_data 500..2000 NoError, |n| p::shared_data_enum(n);
        // Bounds and headers.
        self_recursive_bounds 50..200 NoError, |n| p::self_recursive_bounds(n);
        wide_local_generic_headers 50..200 NoError, |n| p::local_generic_headers(n, false);
        nested_local_generic_headers 5..20 NoError, |n| p::local_generic_headers(n, true);
        wide_header_outlives 100..400 NoError, |n| p::header_outlives(n, 1);
        deep_header_outlives 5..20 NoError, |n| p::header_outlives(10, n);
        marker_of_growing_enums 100..400 Nothing, |n| p::marker_growth(n, 20, false);
        marker_that_growing_enums_lack 100..400 Codes(&["unsatisfied-trait-bound"]), |n| p::marker_growth(n, 20, true);
        derived_types 100..400 Nothing, |n| p::derived_types(n);
        local_types 200..800 Nothing, |n| p::local_types(n);
        // Expressions and statements.
        nested_ifs 18..72 NoError, |n| p::nested_if(n);
        nested_matches 10..40 NoError, |n| p::nested_match(n);
        nested_closures 10..40 NoError, |n| p::nested_closures(n);
        nested_functions 10..40 NoError, |n| p::nested_functions(n);
        nested_loops 18..72 NoError, |n| p::nested_loop_blocks(n);
        nested_parentheses 36..144 NoError, |n| p::parens(n);
        long_sum 1000..4000 NoError, |n| p::sum(n);
        long_list 1000..4000 NoError, |n| p::list(n);
        many_statements 1000..4000 NoError, |n| p::statements(n);
        generic_calls 250..1000 NoError, |n| p::generic_calls(n);
        deferred_questions 250..1000 NoError, |n| p::deferred_questions(n);
        literals_solved_by_later_statements 250..1000 NoError, |n| p::cross_statement_literals(n);
        many_mutable_locals 500..2000 Nothing, |n| p::many_mut_locals(n);
        using_bindings 200..800 Nothing, |n| p::using_bindings(n);
        function_values_used_widely 100..400 NoError, |n| p::fn_value_uses(n, 20);
        function_values_used_deeply 5..20 NoError, |n| p::fn_value_uses(500, n);
        chain_of_function_values 250..1000 NoError, |n| p::fn_value_chain_uses(n);
        closure_choices_of_4 5..20 Nothing, |n| p::nested_closure_choices(4, n);
        closure_choices_of_12 5..20 Nothing, |n| p::nested_closure_choices(12, n);
        pushes_to_top_level_lists 500..2000 NoError, |n| p::pushes_to_top_level_lists(n);
        chain_of_constants 500..2000 Nothing, |n| p::const_chain(n);
        top_level_constants 500..2000 NoError, |n| p::top_level_constants(n);
        wide_const_inference 8..32 Nothing, |n| p::const_inferred_calls(n, 20, 1, false);
        deep_const_inference 5..20 Nothing, |n| p::const_inferred_calls(30, n, 1, false);
        const_inference_of_a_local_function 250..1000 Nothing, |n| p::const_inferred_calls(1, 20, n, false);
        const_inference_across_bodies 250..1000 Nothing, |n| p::const_inferred_calls(1, 20, n, true);
        prefix_operators 1000..4000 NoError, |n| p::prefix_operators(n);
        joined_list 500..2000 NoError, |n| p::joined_list(n);
        shallow_newtype_constructors 100..400 NoError, |n| p::newtype_constructors(n, 1);
        nested_newtype_constructors 5..20 NoError, |n| p::newtype_constructors(100, n);
        function_arguments_across_bodies 100..400 Nothing, |n| p::delayed_function_arguments(n, 1);
        function_arguments_in_each_other 5..20 Nothing, |n| p::delayed_function_arguments(1, n);
        calls_that_know_their_caller 1000..4000 Nothing, |n| p::tracked_calls(n);
        small_functions 250..1000 NoError, |n| p::small_functions(n);
        // Fields, patterns and matches.
        many_fields 500..2000 NoError, |n| p::many_fields(n);
        wide_struct 500..2000 Nothing, |n| p::wide_struct(n);
        wide_values_compared 200..800 Nothing, |n| p::compared_wide_values(n);
        enum_match 500..2000 NoError, |n| p::enum_match(n);
        wide_exhaustive_match 500..2000 NoError, |n| p::exhaustive_enum_matches(n, 1);
        deep_exhaustive_match 5..20 NoError, |n| p::exhaustive_enum_matches(250, n);
        tuple_match 500..2000 NoError, |n| p::flat_tuple_match(n);
        struct_match 500..2000 NoError, |n| p::flat_struct_match(n);
        literal_match 1000..4000 NoError, |n| p::literal_match(n);
        string_match 1000..4000 NoError, |n| p::string_match(n);
        negative_float_match 500..2000 NoError, |n| p::negative_float_match(n);
        guarded_match 500..2000 NoError, |n| p::guarded_match(n);
        literal_and_range_match 500..2000 NoError, |n| p::literal_range_match(n);
        tuple_nest 15..60 NoError, |n| p::tuple_nest(n);
        option_nest 15..60 NoError, |n| p::option_nest(n);
        referenced_pattern_nest 14..56 NoError, |n| p::referenced_pattern_nest(n);
        // Methods and traits.
        local_traits_of_one_method 100..400 Nothing, |n| p::local_traits_of_one_method(n);
        bounded_traits_of_one_method 100..400 Nothing, |n| p::bounded_traits_of_one_method(n);
        inherent_members_of_one_name 200..800 Nothing, |n| p::inherent_members_of_one_name(n);
        same_name_traits 100..400 Nothing, |n| p::same_name_traits(n);
        calls_of_one_trait 100..400 Nothing, |n| p::calls_of_one_trait(n, false);
        calls_of_a_trait_with_a_blanket 100..400 Nothing, |n| p::calls_of_one_trait(n, true);
        struct_of_many_traits 100..400 Nothing, |n| p::struct_of_many_traits(n);
        bound_dispatch 200..800 Nothing, |n| p::bound_dispatch_impls(n);
        trait_value_dispatch 200..800 Nothing, |n| p::trait_value_dispatch_impls(n);
        nested_method_choice 10..40 Nothing, |n| p::nested_method_choice(n);
        instantiation_per_argument 100..400 Nothing, |n| p::instantiation_per_argument(n);
        method_calls_through_bounds 100..400 Nothing, |n| p::param_bounds(n);
        associated_calls_through_bounds 100..400 Nothing, |n| p::param_assoc_calls(n);
        row_traits 100..400 Nothing, |n| p::row_traits(n);
        failing_calls_of_shared_traits 50..200 Each("unknown-method"), |n| p::failing_local_trait_calls(n, true);
        failing_calls_of_own_traits 50..200 Each("unknown-method"), |n| p::failing_local_trait_calls(n, false);
        opaque_results 16..64 NoError, |n| p::opaque_results(n);
        // Requirements.
        supplied_requirements 100..400 NoError, |n| p::supplied_requirements(n, 2, 2, false);
        supplied_requirements_under_providers 15..60 NoError, |n| p::supplied_requirements(2000, n, 2, false);
        supplied_requirements_across_bodies 100..400 NoError, |n| p::supplied_requirements(n, 0, n, true);
        competing_scopes 100..400 NoError, |n| p::competing_scopes(n);
        constrained_competing_scopes 100..400 NoError, |n| p::constrained_competing_scopes(n);
        // Outlives proofs.
        wide_outlives_proofs 100..400 NoError, |n| p::outlives_proofs(n, 1, false);
        deep_outlives_proofs 5..20 NoError, |n| p::outlives_proofs(100, n, false);
        wide_outlives_proofs_with_constants 100..400 NoError, |n| p::outlives_proofs(n, 1, true);
        deep_outlives_proofs_with_constants 5..20 NoError, |n| p::outlives_proofs(100, n, true);
        wide_outlives_proofs_by_head 100..400 NoError, |n| p::outlives_proofs_by_head(n, 1);
        deep_outlives_proofs_by_head 5..20 NoError, |n| p::outlives_proofs_by_head(100, n);
        wide_outlives_proofs_by_argument 100..400 NoError, |n| p::outlives_proofs_by_argument(n, 1);
        deep_outlives_proofs_by_argument 5..20 NoError, |n| p::outlives_proofs_by_argument(100, n);
        conversions_with_outlives_proofs 100..400 NoError, |n| p::conversions_with_outlives_proofs(n, 1);
        conversions_with_deep_outlives_proofs 5..20 NoError, |n| p::conversions_with_outlives_proofs(100, n);
        copies_that_close 100..400 Each("unregistered-auto-closing"), |n| p::copies_with_outlives_proofs(n, 20, true);
        copies_that_do_not_close 100..400 Nothing, |n| p::copies_with_outlives_proofs(n, 20, false);
        // References.
        element_loan_calls 100..400 Nothing, |n| p::element_loan_calls(n);
        element_receiver_pushes 100..400 Nothing, |n| p::element_receiver_pushes(n);
        reference_calls 100..400 Nothing, |n| p::reference_calls(n);
        loans_of_one_local 250..1000 NoError, |n| p::loans_of_one_local(n);
        exclusive_loan_beside_patterns 14..56 NoError, |n| p::unrelated_exclusive_loan(0, n);
        exclusive_loan_in_loops_beside_patterns 10..40 NoError, |n| p::unrelated_exclusive_loan(20, n);
        views_of_many_enums 200..800 Nothing, |n| p::enum_views(n);
        crossing_closures 100..400 Each("crossing-top-level-binding"), |n| p::crossing_chain(n);
    ]);
    // Several modules, or a cost that is not in step with the size.
    all.extend([
        Shape {
            name: "struct_of_many_traits_called_from_modules",
            source: p::struct_of_many_traits_called_from_modules,
            small: 50,
            large: 200,
            says: Nothing,
            power: 1,
            what: What::Check,
        },
        modules("modules_that_call_one_type", p::modules_in_many_units_call_one_type),
        modules("chain_of_modules", |n| p::module_chain(n, Holds::Nothing)),
        modules("chain_of_modules_with_one_trait_name", |n| {
            p::module_chain(n, Holds::ATrait)
        }),
        modules("chain_of_modules_implementing_one_trait", |n| {
            p::module_chain(n, Holds::AnImplementation)
        }),
        modules("chain_of_modules_implementing_their_own_trait", |n| {
            p::module_chain(n, Holds::ItsOwnTrait)
        }),
        Shape {
            what: What::Lint,
            ..modules("linted_derives_of_a_ring_of_modules", p::derives_in_a_ring)
        },
        Shape {
            what: What::Lint,
            ..modules("linted_bodies", |n| one_file(&p::linted_bodies(n)))
        },
        // The text has `n * n` patterns, and each class reads its columns.
        Shape {
            name: "match_of_two_arms_per_column",
            source: |n| one_file(&p::two_arms_per_column(n)),
            small: 10,
            large: 20,
            says: Any("unreachable-match-arm"),
            power: 3,
            what: What::Check,
        },
        // Every test module reaches the initializers of all before it.
        Shape {
            what: What::Tests,
            small: 200,
            large: 800,
            ..modules("tests_of_a_chain_of_modules", p::tested_module_chain)
        },
    ]);
    all
}

fn modules(name: &'static str, source: fn(usize) -> MemorySources) -> Shape {
    Shape {
        name,
        source,
        small: 50,
        large: 200,
        says: NoError,
        power: 1,
        what: What::Check,
    }
}

/// The std that the shapes read, checked once. A measured check leaves
/// nothing behind, so no other measure is spared its work.
struct Warm {
    store: MemoryStore,
    keeps: AtomicBool,
}

impl CacheStore for Warm {
    fn get(&self, kind: EntryKind, key: &hd_base::Hash128) -> Option<std::sync::Arc<[u8]>> {
        self.store.get(kind, key)
    }
    fn put(&self, kind: EntryKind, key: &hd_base::Hash128, bytes: &[u8]) {
        if self.keeps.load(Ordering::Relaxed) {
            self.store.put(kind, key, bytes);
        }
    }
    fn touch(&self, kind: EntryKind, key: &hd_base::Hash128) {
        self.store.touch(kind, key);
    }
}

fn stage_fuel() -> u64 {
    let totals = hd_base::work::totals();
    let fuel = totals.iter().find(|(name, _)| *name == "stage_fuel");
    fuel.expect("the counter").1
}

/// What the check of a shape at one size cost.
#[derive(Clone, Copy, Default)]
struct Cost {
    /// The bytes of its text.
    text: u64,
    fuel: u64,
}

impl Shape {
    fn run(&self, warm: &Warm, src: &MemorySources) -> Output {
        let goal = if self.what == What::Tests {
            Goal::Tests {
                module: None,
                filter: None,
            }
        } else {
            Goal::Analyze
        };
        let packages = Packages {
            lints: self.what == What::Lint,
            ..Packages::default()
        };
        let host = hd_testkit::serial_host(src, warm);
        build_packages(&host, "app", &packages, &goal)
    }

    /// The cost at size `n`, or why its diagnostics are not the expected ones.
    fn cost(&self, warm: &Warm, n: usize) -> Result<Cost, String> {
        let src = (self.source)(n);
        let texts = src
            .list()
            .into_iter()
            .filter_map(|file| src.read(&file.path));
        let text = texts.map(|text| text.len() as u64).sum();
        let before = stage_fuel();
        let out = self.run(warm, &src);
        let fuel = stage_fuel() - before;
        let codes: Vec<&str> = out.diags.code.iter().map(|code| code.as_str()).collect();
        let expected = match self.says {
            Nothing => out.diags.is_empty(),
            NoError => !out.diags.has_errors(),
            Codes(all) => codes == all,
            Each(code) => codes.len() == n && codes.iter().all(|c| *c == code),
            Any(code) => codes.iter().all(|c| *c == code),
        };
        if expected {
            Ok(Cost { text, fuel })
        } else {
            let said: String = out.render().chars().take(400).collect();
            Err(format!(
                "{}: size {n} reports {} rows: {said}",
                self.name,
                codes.len()
            ))
        }
    }

    /// Checks the std bodies that the shape reads, over its least size: a
    /// measured size that was warmed would find its own functions emitted.
    /// The files differ from a measured size's by one more function, and are
    /// one more, since the store also keeps what a list of files says.
    fn warm_up(&self, warm: &Warm) {
        let mut src = (self.source)(LEAST);
        for file in src.list() {
            let text = src.text(&file.path).expect("a file of the set");
            src.insert(&file.path, &format!("{text}\nfn warm_up() -> void: pass\n"));
        }
        src.insert("warm_up.hd", "fn warm_up() -> void: pass\n");
        warm.keeps.store(true, Ordering::Relaxed);
        let _ = self.run(warm, &src);
        warm.keeps.store(false, Ordering::Relaxed);
    }

    /// Whether a unit costs the same at the shape's sizes, or at some multiple
    /// of them.
    fn judge(&self, warm: &Warm) -> Result<String, String> {
        self.warm_up(warm);
        // What a stage costs to start, and a text's first lines.
        let least = self.cost(warm, LEAST).unwrap_or_default();
        let mut failed = Vec::new();
        let mut times = 1;
        while times <= MOST {
            match self.judge_at(warm, &least, self.small * times, self.large * times) {
                Ok(said) => return Ok(said),
                Err(said) => failed.push(said),
            }
            times *= 2;
        }
        Err(failed.join("\n       "))
    }

    /// How many times more a unit of size `at_large` costs than one of size
    /// `at_small`.
    #[expect(clippy::cast_precision_loss, reason = "a ratio, read to two digits")]
    fn judge_at(
        &self,
        warm: &Warm,
        least: &Cost,
        at_small: usize,
        at_large: usize,
    ) -> Result<String, String> {
        let small = self.cost(warm, at_small)?;
        let large = self.cost(warm, at_large)?;
        let grown = |of: fn(&Cost) -> u64| {
            let (least, small, large) = (of(least), of(&small), of(&large));
            large.saturating_sub(least) as f64 / small.saturating_sub(least) as f64
        };
        // Lines inside each other are longer by their indentation.
        let units = (at_large - LEAST) as f64 / (at_small - LEAST) as f64;
        let size = units.max(grown(|cost| cost.text));
        let times = grown(|cost| cost.fuel) / size.powi(self.power);
        let said = format!(
            "{}: {} at {LEAST}, {} at {at_small}, {} at {at_large}, {times:.2} times per unit",
            self.name, least.fuel, small.fuel, large.fuel
        );
        if small.fuel > least.fuel && times <= 1.25 {
            Ok(said)
        } else {
            Err(said)
        }
    }
}

fn main() -> ExitCode {
    let names: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| !arg.starts_with('-'))
        .collect();
    hd_base::work::start();
    hd_command::install_stages().expect("the ported stages");
    let warm = Warm {
        store: MemoryStore::default(),
        keeps: AtomicBool::new(false),
    };
    let mut failed = 0;
    for shape in shapes() {
        if !names.is_empty() && !names.iter().any(|name| shape.name.contains(name.as_str())) {
            continue;
        }
        match shape.judge(&warm) {
            Ok(said) => println!("ok     {said}"),
            Err(said) => {
                failed += 1;
                println!("FAILED {said}");
            }
        }
    }
    println!("{failed} failed");
    ExitCode::from(u8::from(failed > 0))
}
