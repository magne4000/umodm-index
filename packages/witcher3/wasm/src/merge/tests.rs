use super::{Kind, merge, told, told_whole};

/// A made-up script, laid out as the game's are.
const BASE: &str = "\
statemachine class CHero extends CActor
{
	private var strength : float;	default strength = 1.0;
	private var bag : array< SItem >;

	event OnSpawned( data : SData )
	{
		var i : int;

		super.OnSpawned( data );
		strength = 5;

		for( i = 0; i < bag.Size(); i += 1 )
		{
			Use( bag[i] );
		}
	}

	public function Hit( target : CActor, optional hard : bool ) : float
	{
		var damage : float;

		damage = strength * 2.0;
		if( hard )
		{
			damage += 10;
		}
		target.Drain( damage, 'Hit' );

		return damage;
	}

	public function Rest()
	{
		strength = 1.0;
	}
}
";

/// `BASE` with each of `swaps` made, the first text for the second.
fn copy(swaps: &[(&str, &str)]) -> String {
    let mut text = BASE.to_owned();
    for (old, new) in swaps {
        assert_eq!(text.matches(old).count(), 1, "{old}");
        text = text.replace(old, new);
    }
    text
}

fn merged(texts: &[&str]) -> String {
    let mut left = Vec::new();
    let merged = merge(BASE, texts, Kind::Script, &mut |why| left.push(why));
    assert!(left.is_empty(), "{left:?}");
    merged
}

fn names(text: &str) -> Vec<String> {
    let told = told(BASE, text, Kind::Script, "hero.ws");
    told.changes.into_iter().map(|change| change.name).collect()
}

#[test]
fn changes_of_several_mods_are_all_there() {
    let a = copy(&[("strength = 5;", "strength = 50;")]);
    let b = copy(&[
        ("damage += 10;", "damage += 100;"),
        (
            "\tpublic function Rest()",
            "\tpublic function Sleep() { Rest(); }\n\n\tpublic function Rest()",
        ),
    ]);
    let c = copy(&[("Use( bag[i] );", "Use( bag[i] );\n\t\t\tLogIt( i );")]);
    let all = merged(&[&a, &b, &c]);
    let want = copy(&[
        ("strength = 5;", "strength = 50;"),
        ("damage += 10;", "damage += 100;"),
        (
            "\tpublic function Rest()",
            "\tpublic function Sleep() { Rest(); }\n\n\tpublic function Rest()",
        ),
        ("Use( bag[i] );", "Use( bag[i] );\n\t\t\tLogIt( i );"),
    ]);
    assert_eq!(all, want);
    // The order says nothing where nobody changes the same.
    assert_eq!(merged(&[&c, &b, &a]), want);
    assert_eq!(merged(&[&a, BASE]), a);
    assert_eq!(merged(&[&a, &a]), a);
    assert_eq!(merged(&[]), BASE);
}

#[test]
fn a_copy_laid_out_otherwise_changes_nothing_by_it() {
    let own = BASE
        .replace('\t', "    ")
        .replace("( ", "(")
        .replace(" )", ")");
    let own = own.replace("\n\n", "\n").replace('\n', "\r\n");
    assert!(names(&own).is_empty());
    let own = own.replace("strength = 5;", "strength = 6;");
    assert_eq!(names(&own), ["CHero.OnSpawned"]);
    assert_eq!(merged(&[&own]), copy(&[("strength = 5;", "strength = 6;")]));
}

#[test]
fn two_places_of_one_line_are_two_changes() {
    let a = copy(&[(
        "target.Drain( damage, 'Hit' );",
        "target.Drain( damage * 3, 'Hit' );",
    )]);
    let b = copy(&[(
        "target.Drain( damage, 'Hit' );",
        "target.Drain( damage, 'Blow' );",
    )]);
    let both = "target.Drain( damage * 3, 'Blow' );";
    let want = copy(&[("target.Drain( damage, 'Hit' );", both)]);
    assert_eq!(merged(&[&a, &b]), want);
    // Side by side they are one: the last has it.
    let c = copy(&[("i < bag.Size()", "i < bag.Size() && a")]);
    let d = copy(&[("i < bag.Size()", "i < bag.Size() || b")]);
    assert_eq!(merged(&[&c, &d]), d);
    assert_eq!(merged(&[&d, &c]), c);
}

#[test]
fn the_last_has_what_several_change_and_the_rest_is_merged() {
    let a = copy(&[
        ("strength = 5;", "strength = 7;"),
        ("return damage;", "return damage + 1;"),
    ]);
    let b = copy(&[("strength = 5;", "strength = 9;")]);
    let want = copy(&[
        ("strength = 5;", "strength = 9;"),
        ("return damage;", "return damage + 1;"),
    ]);
    assert_eq!(merged(&[&a, &b]), want);
}

#[test]
fn additions_at_one_place_are_all_there_once() {
    let hook = "strength = 5;\n\t\tShared();";
    let a = copy(&[("strength = 5;", &format!("{hook}\n\t\tStartA();"))]);
    let b = copy(&[("strength = 5;", hook)]);
    let c = copy(&[("strength = 5;\n", "strength = 5;\n\n\t\tShared();\n")]);
    // The same text at one place, whatever blank lines are around.
    assert_eq!(merged(&[&b, &c]).matches("Shared();").count(), 1);
    let both = merged(&[
        &a,
        &copy(&[("strength = 5;", "strength = 5;\n\t\tStartB();")]),
    ]);
    assert!(both.contains("StartA();\n\t\tStartB();"), "{both}");

    // Members, each a change by itself: one both add is there once.
    let shared = "\tprivate var shared : int;\n";
    let rest = "\tpublic function Rest()";
    let a = copy(&[(rest, &format!("{shared}\tprivate var a : int;\n\n{rest}"))]);
    let b = copy(&[(
        rest,
        &format!("{shared}\tprivate var b, shared2 : int;\n\n{rest}"),
    )]);
    let both = merged(&[&a, &b]);
    for name in ["shared :", "a :", "b, shared2 :"] {
        assert_eq!(both.matches(&format!("var {name}")).count(), 1, "{both}");
    }
}

#[test]
fn variables_come_before_the_code_and_once() {
    let a = copy(&[
        (
            "var i : int;",
            "var i : int;\n\t\tvar name : string;\n\t\tvar k, n : int;",
        ),
        ("strength = 5;", "strength = 5;\n\t\tname = \"a\"; k = n;"),
    ]);
    let b = copy(&[
        (
            "var i : int;\n",
            "var i : int;\n\t\tvar n, m : int;\n\t\tStart();\n",
        ),
        ("strength = 5;", "strength = 5;\n\t\tn = m;"),
    ]);
    let both = merged(&[&a, &b]);
    let start = both.find("event OnSpawned").unwrap();
    let body = &both[start..both.find("super.OnSpawned").unwrap()];
    for (declared, times) in [
        ("name : string", 1),
        ("k, n : int", 1),
        ("var m : int", 1),
        ("n, m", 0),
    ] {
        assert_eq!(
            body.matches(declared).count(),
            times,
            "{declared} in {body}"
        );
    }
    assert!(
        body.find("var m").unwrap() < body.find("Start();").unwrap(),
        "{body}"
    );
}

#[test]
fn a_variable_two_mods_declare_otherwise_is_the_last_s_with_all_that_uses_it() {
    let var = (
        "var damage : float;",
        "var damage : float;\n\t\tvar bonus : int;",
    );
    let a = copy(&[
        var,
        ("damage += 10;", "damage += 10 + bonus;"),
        ("strength = 5;", "strength = 6;"),
    ]);
    let b = copy(&[
        (
            "var damage : float;",
            "var damage : float;\n\t\tvar bonus : string;",
        ),
        ("return damage;", "Log( bonus );\n\t\treturn damage;"),
    ]);
    let want = copy(&[
        ("strength = 5;", "strength = 6;"),
        (
            "var damage : float;",
            "var damage : float;\n\t\tvar bonus : string;",
        ),
        ("return damage;", "Log( bonus );\n\t\treturn damage;"),
    ]);
    assert_eq!(merged(&[&a, &b]), want);
}

#[test]
fn a_part_that_opens_goes_with_the_part_that_closes() {
    let around = copy(&[
        (
            "\t\tdamage = strength * 2.0;",
            "\t\tif( CanHit() ) {\n\t\tdamage = strength * 2.0;",
        ),
        ("\n\t\treturn damage;", "\t\t}\n\t\treturn damage;"),
    ]);
    let told = told(BASE, &around, Kind::Script, "hero.ws").changes;
    assert_eq!(told.len(), 2);
    assert!(told[0].group.is_some() && told[0].group == told[1].group);
    // Another has what the closing one is put in the place of.
    let other = copy(&[(
        "target.Drain( damage, 'Hit' );\n\n\t\treturn damage;",
        "return target.Take( damage );",
    )]);
    assert_eq!(merged(&[&around, &other]), other);
    let apart = copy(&[("strength = 1.0;\n\t}", "strength = 2.0;\n\t}")]);
    let both = merged(&[&around, &apart]);
    assert!(both.contains("if( CanHit() ) {") && both.contains("strength = 2.0;"));
}

#[test]
fn an_else_goes_with_its_if() {
    let around = copy(&[(
        "\t\tstrength = 5;\n",
        "\t\tif( IsStrong() )\n\t\tstrength = 5;\n\t\telse\n\t\t{\n\t\t\tstrength = 1;\n\t\t}\n",
    )]);
    let before = copy(&[("\t\tstrength = 5;\n", "\t\tEat();\n\t\tstrength = 5;\n")]);
    // What is added between the two would be all the `if` is of.
    assert_eq!(merged(&[&before, &around]), around);
    assert_eq!(merged(&[&around, &before]), before);
}

#[test]
fn variables_have_no_order() {
    let sorted = copy(&[(
        "\t\tvar damage : float;\n",
        "\t\tvar name : string;\n\n\t\tvar bonus, damage : float;\n",
    )]);
    let other = copy(&[
        (
            "\t\tvar damage : float;\n",
            "\t\tvar bonus : float; var damage : int;\n",
        ),
        ("return damage;", "return damage * bonus;"),
    ]);
    let both = merged(&[&sorted, &other]);
    let want =
        "\t\tvar damage : int;\n\t\tvar name : string;\n\t\tvar bonus : float;\n\n\t\tdamage =";
    assert!(both.contains(want), "{both}");
}

#[test]
fn a_function_added_beside_another_is_whole() {
    // Both end as the function before them does, so a comparison may say either's
    // closing brace is that one's.
    let first = "\tpublic function A()\n\t{\n\t\tDo( 'a' );\n\t}\n\n";
    let second = "\tpublic function B()\n\t{\n\t\tDo( 'b' );\n\t}\n\n";
    let rest = "\tpublic function Rest()";
    let a = copy(&[(rest, &format!("{first}{rest}"))]);
    let b = copy(&[
        (rest, &format!("{second}{rest}")),
        ("\n\t\treturn damage;\n", "\t\tEnd();\n\t\treturn damage;\n"),
    ]);
    assert_eq!(names(&a), ["CHero.A"]);
    let both = merged(&[&a, &b]);
    assert!(both.contains(&format!("{first}{second}{rest}")), "{both}");
    // One function of two mods, each with its own body: the last has it.
    let c = copy(&[(rest, &format!("{}{rest}", first.replace("'a'", "'c'")))]);
    let both = merged(&[&a, &c]);
    assert_eq!(both, c);
}

#[test]
fn a_comment_is_no_change_and_stays_whole() {
    // A brace in one is none.
    let own = copy(&[
        ("strength = 5;", "strength = 5; // so strong"),
        (
            "damage += 10;",
            "/* if( hard )\n\t\t\t{\n\t\t\t} */\n\t\t\tdamage += 10;",
        ),
        ("return damage;", "//return 0;\n\t\treturn damage;"),
    ]);
    assert!(names(&own).is_empty());
    // One that comes with what a mod adds goes with it.
    let added = "// hats\n\t\t/* one\n\t\t} */\n\t\tHat();";
    let hat = copy(&[("strength = 5;", &format!("strength = 5;\n\t\t{added}"))]);
    assert_eq!(merged(&[&own, &hat.replace('\n', "\r\n")]), hat);
}

#[test]
fn what_a_change_is_of_is_told() {
    let a = copy(&[
        ("damage += 10;", "damage += 11;"),
        (
            "private var bag : array< SItem >;",
            "private var bag : array< SItem >;\n\tprivate var hat : SItem;",
        ),
    ]);
    let told = told(BASE, &a, Kind::Script, "hero.ws").changes;
    assert_eq!(
        told.iter()
            .map(|it| (it.name.as_str(), it.adds.len(), it.from == it.to))
            .collect::<Vec<_>>(),
        [("CHero.hat", 1, true), ("CHero.Hit", 0, false)]
    );
    assert_eq!(told[0].adds, ["CHero.hat=SItem"]);
    assert_eq!(
        told_whole("class A {}", Kind::Script, "a.ws")[0].name,
        "a.ws"
    );
}

#[test]
fn a_copy_of_an_older_file_takes_nothing_out() {
    let swaps = [
        ("\t\tsuper.OnSpawned( data );\n", ""),
        ("\tprivate var bag : array< SItem >;\n", ""),
        ("damage += 10;", "damage += 12;"),
    ];
    let is_older = |text: &str| told(BASE, text, Kind::Script, "hero.ws").is_older;
    // The game has its bag since, and calls `super` since.
    let older = copy(&swaps);
    assert!(is_older(&older));
    assert_eq!(
        merged(&[&older]),
        copy(&[("damage += 10;", "damage += 12;")])
    );
    // What the mod has where the game has a function it does not know comes beside it.
    let rest = "\tpublic function Rest()\n\t{\n\t\tstrength = 1.0;\n\t}\n";
    let nap = "\tpublic function Nap()\n\t{\n\t\tstrength = 2.0;\n\t}\n";
    let older = copy(&[(rest, nap)]);
    assert!(is_older(&older));
    let both = merged(&[&older]);
    assert!(both.contains(rest) && both.contains(nap), "{both}");

    // One that takes a line out does it on purpose, and so does one that has what it
    // takes out in a comment.
    let own = copy(&swaps[..1]);
    assert!(!is_older(&own));
    assert_eq!(merged(&[&own]), own);
    let own = copy(&[(rest, &format!("/*{rest}*/\n"))]);
    assert!(!is_older(&own));
    assert!(!merged(&[&own]).contains("function Rest"));
}

#[test]
fn a_table_and_a_markup_merge_line_by_line() {
    let base = "id;name\n1;sword\n2;axe\n3;bow\n";
    let a = base.replace("1;sword", "1;long sword");
    let b = base.replace("3;bow\n", "3;bow\n4;club\n");
    let both = merge(base, &[&a, &b], Kind::Plain, &mut |_| {});
    assert_eq!(both, "id;name\n1;long sword\n2;axe\n3;bow\n4;club\n");

    let base = "<items>\n\t<item name=\"Sword\" price=\"10\" weight=\"3\"/>\n\t<item name=\"Axe\" price=\"5\"/>\n</items>\n";
    let a = base
        .replace("price=\"10\"", "price=\"1\"")
        .replace("</items>", "\t<item name=\"Bow\"/>\n</items>");
    let b = base
        .replace("weight=\"3\"", "weight=\"1\"")
        .replace("</items>", "\t<item name=\"Club\"/>\n</items>");
    let both = merge(base, &[&a, &b], Kind::Markup, &mut |_| {});
    assert!(
        both.contains("<item name=\"Sword\" price=\"1\" weight=\"1\"/>"),
        "{both}"
    );
    assert!(
        both.contains("<item name=\"Bow\"/>\n\t<item name=\"Club\"/>\n</items>"),
        "{both}"
    );
}
