//! The checker's cost grows in step with the program (#1531), and that of a
//! test program's build with its modules (#2063): each shape runs at two sizes,
//! and the instructions the stages ran (`stage_fuel`) may grow by a quarter
//! more than the size does. The fuel of the shape's least size is taken off first:
//! it is what a stage costs to start.
//!
//! The counts are exact, and equal in every run of one build. But a stage's
//! allocator walks the blocks freed since it last did (`std.rt.alloc.reclaim`)
//! whenever the heap wants a page, and one walk more or less was 4 to 7 million
//! instructions, at sizes that move with each change to the compiler or to std.
//! So a shape that costs little is checked as many copies in one program,
//! until its small size costs [`CLEAR`] more than its least.
//!
//! The count belongs to the process, so each process checks its shapes in
//! turn, and one process per core has a part of them.
//! These checks run the shapes whose names hold a `NAME`, or all of them:
//! `cargo test -p hd_command --features stage-conformance
//! --test checker_work -- NAME...`

use std::process::{Command, ExitCode, Stdio};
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
    /// The size whose cost is taken off the others: what a stage costs to
    /// start, and what the shape does whatever its size.
    least: usize,
    small: usize,
    large: usize,
    says: Says,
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

/// The least size of most shapes.
const LEAST: usize = 2;

/// The fewest instructions by which a small size's cost is above the least
/// size's. A walk of 7 million more or less then moves the ratio by less than
/// the quarter that it may grow.
const CLEAR: u64 = 40_000_000;

/// The most copies of a shape in one program.
const COPIES: usize = 64;

/// `shapes!(name small..large says: |n| text)`.
macro_rules! shapes {
    ($($name:ident $small:literal..$large:literal $says:expr, |$n:ident| $text:expr;)*) => {
        [$(Shape {
            name: stringify!($name),
            source: |$n| one_file(&$text),
            least: LEAST,
            small: $small,
            large: $large,
            says: $says,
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
        supplied_requirements_under_providers 5..20 NoError, |n| p::supplied_requirements(250, n, 2, false);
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
    // Several modules, another least size, or a text that is not in step with
    // the size.
    all.extend([
        // Its type doubles at each level until it is too large, before the
        // least size.
        Shape {
            name: "doubled_references",
            source: |n| one_file(&p::doubled_references(n)),
            least: 20,
            small: 80,
            large: 320,
            says: Codes(&["type-too-large"]),
            what: What::Check,
        },
        Shape {
            name: "struct_of_many_traits_called_from_modules",
            source: p::struct_of_many_traits_called_from_modules,
            least: LEAST,
            small: 50,
            large: 200,
            says: Nothing,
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
        // The text has `n * n` patterns, and the cost grows as the text does.
        Shape {
            name: "match_of_two_arms_per_column",
            source: |n| one_file(&p::two_arms_per_column(n)),
            least: LEAST,
            small: 10,
            large: 40,
            says: Any("unreachable-match-arm"),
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
        least: LEAST,
        small: 50,
        large: 200,
        says: NoError,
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
#[derive(Clone, Copy)]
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

    /// `copies` of the program of size `n`, each a module.
    fn program(&self, n: usize, copies: usize) -> MemorySources {
        let mut src = (self.source)(n);
        if copies > 1 {
            let text = src.text("main.hd").expect("a copied shape's one file");
            for i in 1..copies {
                src.insert(&format!("copy_{i}.hd"), &text);
            }
        }
        src
    }

    /// What `copies` of the program of size `n` cost, and what was said.
    fn measured(&self, warm: &Warm, n: usize, copies: usize) -> (Cost, Output) {
        let src = self.program(n, copies);
        let texts = src
            .list()
            .into_iter()
            .filter_map(|file| src.read(&file.path));
        let text = texts.map(|text| text.len() as u64).sum();
        let before = stage_fuel();
        let out = self.run(warm, &src);
        let fuel = stage_fuel() - before;
        (Cost { text, fuel }, out)
    }

    /// The cost at size `n`, or why its diagnostics are not the expected ones.
    fn cost(&self, warm: &Warm, n: usize, copies: usize) -> Result<Cost, String> {
        let (cost, out) = self.measured(warm, n, copies);
        let codes: Vec<&str> = out.diags.code.iter().map(|code| code.as_str()).collect();
        let expected = match self.says {
            Nothing => out.diags.is_empty(),
            NoError => !out.diags.has_errors(),
            Codes(all) => codes == all.repeat(copies),
            Each(code) => codes.len() == n * copies && codes.iter().all(|c| *c == code),
            Any(code) => codes.iter().all(|c| *c == code),
        };
        if expected {
            Ok(cost)
        } else {
            let said: String = out.render().chars().take(400).collect();
            Err(format!(
                "{}: size {n}, {copies} times, reports {} rows: {said}",
                self.name,
                codes.len()
            ))
        }
    }

    /// The cost of the least size and of the small one, and the copies whose
    /// costs those are: enough that the two are [`CLEAR`] apart. The least
    /// size may say anything: a program so small lacks some shapes' error.
    ///
    /// cost: two checks for each step, of which a shape takes four or fewer.
    fn base(&self, warm: &Warm) -> Result<(Cost, Cost, usize), String> {
        let one_file = (self.source)(self.least).list().len() == 1;
        let mut copies = 1;
        loop {
            let (least, _) = self.measured(warm, self.least, copies);
            let small = self.cost(warm, self.small, copies)?;
            let apart = small.fuel.saturating_sub(least.fuel);
            if apart >= CLEAR || !one_file || copies == COPIES {
                return Ok((least, small, copies));
            }
            let more = CLEAR.div_ceil(apart.max(1)).clamp(2, 8);
            copies = COPIES.min(copies * usize::try_from(more).expect("8 at most"));
        }
    }

    /// Checks the std bodies that the shape reads, over its least size: a
    /// measured size that was warmed would find its own functions emitted.
    /// The files differ from a measured size's by one more function, and are
    /// one more, since the store also keeps what a list of files says.
    fn warm_up(&self, warm: &Warm) {
        let mut src = (self.source)(self.least);
        for file in src.list() {
            let text = src.text(&file.path).expect("a file of the set");
            src.insert(&file.path, &format!("{text}\nfn warm_up() -> void: pass\n"));
        }
        src.insert("warm_up.hd", "fn warm_up() -> void: pass\n");
        warm.keeps.store(true, Ordering::Relaxed);
        let _ = self.run(warm, &src);
        warm.keeps.store(false, Ordering::Relaxed);
    }

    /// How many times more a unit of the large size costs than one of the
    /// small size.
    #[expect(clippy::cast_precision_loss, reason = "a ratio, read to two digits")]
    fn judge(&self, warm: &Warm) -> Result<String, String> {
        self.warm_up(warm);
        let (least, small, copies) = self.base(warm)?;
        let large = self.cost(warm, self.large, copies)?;
        let grown = |of: fn(&Cost) -> u64| {
            let (least, small, large) = (of(&least), of(&small), of(&large));
            large.saturating_sub(least) as f64 / small.saturating_sub(least) as f64
        };
        // Lines inside each other are longer by their indentation.
        let units = (self.large - self.least) as f64 / (self.small - self.least) as f64;
        let size = units.max(grown(|cost| cost.text));
        let times = grown(|cost| cost.fuel) / size;
        let said = format!(
            "{}: {} at {}, {} at {}, {} at {}, {copies} times over: {times:.2} times per unit",
            self.name, least.fuel, self.least, small.fuel, self.small, large.fuel, self.large
        );
        if small.fuel > least.fuel && times <= 1.25 {
            Ok(said)
        } else {
            Err(said)
        }
    }
}

/// What the command line asks for.
#[derive(Default)]
struct Asked {
    /// The shapes that hold one of these, or all shapes for none.
    names: Vec<String>,
    /// But not those that hold one of these.
    skipped: Vec<String>,
    /// The part of the shapes that this process checks, of how many.
    part: Option<(usize, usize)>,
    list: bool,
}

impl Asked {
    /// Reads what `cargo test` and `scripts/ci-tests.sh` pass every test
    /// binary: the value of an option is no shape's name.
    fn read(args: impl Iterator<Item = String>) -> Asked {
        let mut asked = Asked::default();
        let mut args = args;
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--skip" => asked.skipped.extend(args.next()),
                "--test-threads" | "--color" | "--format" => {
                    let _ = args.next();
                }
                "--part" => {
                    let part = args.next().expect("--part K/N");
                    let (k, n) = part.split_once('/').expect("--part K/N");
                    asked.part = Some((k.parse().expect("K"), n.parse().expect("N")));
                }
                "--list" => asked.list = true,
                _ if arg.starts_with('-') => {}
                _ => asked.names.push(arg),
            }
        }
        asked
    }

    fn shapes(&self) -> Vec<Shape> {
        let mut all = shapes();
        let holds = |shape: &Shape, names: &[String]| {
            names.iter().any(|name| shape.name.contains(name.as_str()))
        };
        all.retain(|shape| {
            (self.names.is_empty() || holds(shape, &self.names)) && !holds(shape, &self.skipped)
        });
        all
    }
}

/// Checks the shapes of part `k` of `n`, and says how many failed.
fn check(shapes: &[Shape], (k, n): (usize, usize)) -> usize {
    hd_base::work::start();
    hd_command::install_stages().expect("the ported stages");
    let warm = Warm {
        store: MemoryStore::default(),
        keeps: AtomicBool::new(false),
    };
    let mut failed = 0;
    for shape in shapes.iter().skip(k).step_by(n) {
        match shape.judge(&warm) {
            Ok(said) => println!("ok     {said}"),
            Err(said) => {
                failed += 1;
                println!("FAILED {said}");
            }
        }
    }
    failed
}

/// Checks `n` parts, each in a process of its own, and says how many of the
/// processes failed.
///
/// cost: one more check of std for each process; on 4 cores all the shapes
/// take 23 s and 68 CPU seconds (2026-12-27).
fn check_apart(n: usize) -> usize {
    let test = std::env::current_exe().expect("this test's path");
    let parts: Vec<_> = (0..n)
        .map(|k| {
            Command::new(&test)
                .args(std::env::args_os().skip(1))
                .args(["--part", &format!("{k}/{n}")])
                .stdout(Stdio::piped())
                .spawn()
                .expect("a process of this test")
        })
        .collect();
    let mut failed = 0;
    for part in parts {
        let part = part.wait_with_output().expect("the part ends");
        print!("{}", String::from_utf8_lossy(&part.stdout));
        failed += usize::from(!part.status.success());
    }
    failed
}

fn main() -> ExitCode {
    let asked = Asked::read(std::env::args().skip(1));
    let shapes = asked.shapes();
    if asked.list {
        for shape in &shapes {
            println!("{}: test", shape.name);
        }
        return ExitCode::SUCCESS;
    }
    let failed = if let Some(part) = asked.part {
        check(&shapes, part)
    } else {
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let failed = check_apart(cores.min(shapes.len()));
        println!("{} shapes, {failed} of the processes failed", shapes.len());
        failed
    };
    ExitCode::from(u8::from(failed > 0))
}
