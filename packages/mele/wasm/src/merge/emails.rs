//! `.emm`: messages for the second game's private terminal. Each gets a
//! condition that sends it, a transition that marks it sent, and its part in
//! each of the terminal's four sequences.

use serde::Deserialize;

use super::object::{self, List, Object};
use super::package::{Game, Name, Package, Reader, put};
use super::port::Port;
use super::props::Value;
use super::types::Types;

#[derive(Deserialize)]
struct Manifest {
    game: String,
    #[serde(rename = "modName")]
    name: String,
    #[serde(rename = "inMemoryBool")]
    while_true: Option<i32>,
    #[serde(default)]
    emails: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    email_name: String,
    status_plot_int: i32,
    trigger_conditional: Option<String>,
    #[serde(default)]
    title_str_ref: i32,
    #[serde(default)]
    desc_str_ref: i32,
    read_transition: Option<i32>,
}

pub struct Email {
    entry: Entry,
    /// The mod's name, as its file has it.
    of: String,
    while_true: Option<i32>,
    condition: i32,
    transition: i32,
}

/// The messages of every mod's file. The numbers of their conditions and
/// their transitions start at `condition` and `transition`.
pub fn emails(files: &[String], condition: i32, transition: i32) -> Result<Vec<Email>, String> {
    let mut emails: Vec<Email> = Vec::new();
    for text in files {
        let manifest: Manifest = serde_json::from_str(&super::tables::strict(text))
            .map_err(|error| format!("a file of messages is invalid JSON: {error}"))?;
        if Game::parse(&manifest.game) != Some(Game::Le2) {
            return Err(format!(
                "the messages of {} are for {}",
                manifest.name, manifest.game
            ));
        }
        for entry in manifest.emails {
            let at = emails.len() as i32;
            emails.push(Email {
                entry,
                of: manifest.name.clone(),
                while_true: manifest.while_true,
                condition: condition + at,
                transition: transition + at,
            });
        }
    }
    Ok(emails)
}

impl Email {
    fn name(&self) -> String {
        format!("DLC_MOD_{}_{}", self.of, self.entry.email_name)
    }
}

/// The condition that sends each one, as a function.
pub fn functions(emails: &[Email]) -> Vec<(String, String)> {
    let functions = emails.iter().map(|email| {
        let name = format!("F{}", email.condition);
        let given = email
            .entry
            .trigger_conditional
            .as_deref()
            .unwrap_or_default();
        let body = if given.is_empty() {
            format!(
                "local BioGlobalVariableTable gv;gv = bioWorld.GetGlobalVariables();\
                 return gv.GetInt({}) == 0;",
                email.entry.status_plot_int
            )
        } else {
            given.to_owned()
        };
        let text = format!(
            "public function bool {name}(BioWorldInfo bioWorld, int Argument) {{ {body} }}"
        );
        (name, text)
    });
    functions.collect()
}

/// Adds the transitions that send them to a package's map.
pub fn transitions(package: &mut Package, emails: &[Email]) -> Result<(), String> {
    let map = (1..=package.exports.len() as i32)
        .find(|&index| {
            package.class_name(index) == "BioStateEventMap"
                && package.object_name(index).is("StateTransitionMap")
        })
        .ok_or("it holds no transitions")?;
    let mut data = package.data(map)?.into_owned();
    let at = super::props::end(package, map, &data)?;
    let count = Reader::new(&data, at).count()? + emails.len();
    data[at..at + 4].copy_from_slice(&(count as i32).to_le_bytes());
    for email in emails {
        // Two plot bools say that a message came; the message's own number
        // that it is not read yet.
        let sent = [
            [0, 0, 4328, 1, 0].as_slice(),
            &[0, 0, 4321, 1, 0],
            &[4, 1, email.entry.status_plot_int, 1, 0, 0],
        ];
        let parts = [email.transition, 0, sent.len() as i32].into_iter();
        parts
            .chain(sent.into_iter().flatten().copied())
            .for_each(|part| put(&mut data, part));
    }
    package.set_data(map, data);
    Ok(())
}

const LEVEL: &str = "TheWorld.PersistentLevel.Main_Sequence";

fn find(package: &Package, path: &str) -> Result<i32, String> {
    let path = format!("{LEVEL}.{path}");
    package
        .find_export(&path)
        .ok_or_else(|| format!("{} holds no {path}", package.file))
}

/// Adds `to` to what the output `Out` of `from` starts.
fn link(package: &mut Package, from: i32, to: i32) -> Result<(), String> {
    object::change(package, from, |package, list| {
        let mut outputs = list.items_mut("OutputLinks").into_iter().flatten();
        let out = outputs.find(|output| output.text("LinkDesc").as_deref() == Some("Out"));
        if let Some(links) = out.and_then(|out| out.items_mut("Links")) {
            links.push(input(package, to));
        }
        Ok(())
    })
}

/// The first input of `to`.
fn input(package: &mut Package, to: i32) -> List {
    let mut link = List::default();
    link.set(package, "LinkedOp", Value::Object(to));
    link.set(package, "InputLinkIdx", Value::Int(0));
    link
}

/// What the output `at` of `index` starts first.
fn next(package: &Package, index: i32, at: usize) -> Result<Option<i32>, String> {
    let list = Object::open(package, index)?.list;
    let output = list.items("OutputLinks").get(at);
    Ok(output.and_then(|output| output.items("Links").first()?.int("LinkedOp")))
}

fn unlink(package: &mut Package, index: i32) -> Result<(), String> {
    object::change(package, index, |_, list| {
        for output in list.items_mut("OutputLinks").into_iter().flatten() {
            if let Some(links) = output.items_mut("Links") {
                links.clear();
            }
        }
        Ok(())
    })
}

/// Makes `index` a part of `sequence`.
fn join(package: &mut Package, index: i32, sequence: i32) -> Result<(), String> {
    object::change(package, sequence, |package, list| {
        let mut objects = list.objects("SequenceObjects");
        objects.push(index);
        list.set_objects(package, "SequenceObjects", &objects);
        Ok(())
    })?;
    object::change(package, index, |package, list| {
        list.set(package, "ParentSequence", Value::Object(sequence));
        list.remove("ObjPosX");
        list.remove("ObjPosY");
        Ok(())
    })
}

fn comment(package: &mut Package, index: i32, text: &str) -> Result<(), String> {
    object::change(package, index, |package, list| {
        list.set_texts(package, "m_aObjComment", &[text]);
        Ok(())
    })
}

/// The part of the terminal's package the messages go to, and the template
/// each is a copy of.
struct Part {
    sequence: i32,
    /// The part's last step, which the next one follows.
    last: i32,
}

impl Part {
    /// Adds a copy of `template` for `email`, after the last one.
    fn add(
        &mut self,
        package: &mut Package,
        templates: &Package,
        types: &Types,
        template: i32,
        email: &Email,
    ) -> Result<i32, String> {
        let name = email.name();
        let added = Port::graft(templates, package, types, template, self.sequence)?;
        let named = package.put_name(&Name::parse(&name));
        package.place(added, self.sequence, named);
        join(package, added, self.sequence)?;
        comment(package, added, &name)?;
        link(package, self.last, added)?;
        self.last = added;
        Ok(added)
    }
}

/// Sets the number `value` in the step of the class `class` in `of`.
fn number(
    package: &mut Package,
    of: i32,
    class: &str,
    value: i32,
    text: Option<String>,
) -> Result<(), String> {
    let steps = package.children(of).into_iter();
    let step = steps
        .into_iter()
        .find(|&step| package.class_name(step) == class);
    let step = step.ok_or_else(|| format!("the template holds no {class}"))?;
    let name = if class == "SeqVar_Int" {
        "IntValue"
    } else {
        "m_nIndex"
    };
    object::set(package, step, name, Value::Int(value))?;
    text.map_or(Ok(()), |text| comment(package, step, &text))
}

/// Adds the messages to the package of the terminal, `BioD_Nor_103Messages`.
/// `templates`: Mod Manager's package of the sequences one message needs.
pub fn terminal(
    package: &mut Package,
    templates: &Package,
    types: &Types,
    emails: &[Email],
) -> Result<(), String> {
    let out_of = |package: &Package, sequence: i32, test: &dyn Fn(&List) -> bool| {
        let objects = Object::open(package, sequence)?
            .list
            .objects("SequenceObjects");
        for step in objects.into_iter().filter(|&step| step > 0) {
            if test(&Object::open(package, step)?.list) {
                return Ok(step);
            }
        }
        Err(format!("{} has no last step", package.path(sequence)))
    };
    let sequence = find(package, "Send_Messages")?;
    let ends = |list: &List| {
        let outputs = list.items("OutputLinks");
        outputs.len() == 1 && outputs[0].items("Links").is_empty()
    };
    let mut send = Part {
        sequence,
        last: out_of(package, sequence, &ends)?,
    };

    let last = find(package, "Mark_Read.DLC_CER")?;
    let mut mark = Part {
        sequence: find(package, "Mark_Read")?,
        last,
    };
    let after_mark = next(package, last, 0)?.ok_or("nothing follows its last read message")?;
    unlink(package, last)?;

    let sequence = find(package, "Display_Messages")?;
    let after_display = find(package, "Display_Messages.SeqCond_CompareBool_0")?;
    let shows = |list: &List| {
        let mut links = list
            .items("OutputLinks")
            .iter()
            .flat_map(|output| output.items("Links"));
        links.any(|link| link.int("LinkedOp") == Some(after_display))
    };
    let mut display = Part {
        sequence,
        last: out_of(package, sequence, &shows)?,
    };
    unlink(package, display.last)?;
    let shown = display.last;

    let archive = find(package, "Archive_Message")?;
    let switch = find(package, "Archive_Message.SeqAct_Switch_0")?;
    let after_archive = find(package, "Archive_Message.BioSeqAct_PMCheckConditional_1")?;
    let set_like = next(package, switch, 0)?.ok_or("its archive sets nothing")?;
    let linked = Object::open(package, set_like)?.list;
    let linked = linked
        .items("VariableLinks")
        .first()
        .map(|link| link.objects("LinkedVariables"));
    let plot_like = linked.and_then(|linked| linked.first().copied());
    let plot_like = plot_like.ok_or("its archive sets no number")?;

    for email in emails {
        let Email { entry, of, .. } = email;
        let name = email.name();
        let status = entry.status_plot_int;
        let short = &entry.email_name;

        let template = if email.while_true.is_some() {
            "Send_MessageTemplate_BoolCheck"
        } else {
            "Send_MessageTemplate"
        };
        let template = find(templates, template)?;
        let added = send.add(package, templates, types, template, email)?;
        let text = Some(format!("Time for {short}?"));
        number(
            package,
            added,
            "BioSeqAct_PMCheckConditional",
            email.condition,
            text,
        )?;
        let text = Some(format!("Send {short} message."));
        number(
            package,
            added,
            "BioSeqAct_PMExecuteTransition",
            email.transition,
            text,
        )?;
        if let Some(state) = email.while_true {
            let text = Some(format!("Is {of} installed?"));
            number(package, added, "BioSeqAct_PMCheckState", state, text)?;
        }

        let template = if entry.read_transition.is_some() {
            "Mark_Read_Transition"
        } else {
            "Mark_ReadTemplate"
        };
        let template = find(templates, template)?;
        let added = mark.add(package, templates, types, template, email)?;
        number(
            package,
            added,
            "BioSeqVar_StoryManagerInt",
            status,
            Some(short.clone()),
        )?;
        if let Some(transition) = entry.read_transition {
            let text = Some(format!("Trigger {short} read transition"));
            number(
                package,
                added,
                "BioSeqAct_PMExecuteTransition",
                transition,
                text,
            )?;
        }

        let template = find(templates, "Display_MessageTemplate")?;
        let added = display.add(package, templates, types, template, email)?;
        let like = Object::open(package, shown)?;
        object::change(package, added, |_, list| {
            list.take(like.list, "VariableLinks");
            Ok(())
        })?;
        number(package, added, "BioSeqVar_StoryManagerInt", status, None)?;
        let outputs = Object::open(package, switch)?
            .list
            .items("OutputLinks")
            .len() as i32;
        number(package, added, "SeqVar_Int", outputs + 1, None)?;
        for step in package.children(added) {
            if package.class_name(step) != "BioSeqVar_StrRef" {
                continue;
            }
            let variable = Object::open(package, step)?.list.name(package, "VarName");
            let text = match variable.map(|name| name.to_string()).as_deref() {
                Some("Title StrRef") => entry.title_str_ref,
                Some("Desc StrRef") => entry.desc_str_ref,
                _ => continue,
            };
            object::set(package, step, "m_srValue", Value::StringRef(text))?;
        }

        let set = object::copy(package, set_like)?;
        join(package, set, archive)?;
        link(package, set, after_archive)?;
        object::change(package, switch, |package, list| {
            let mut output = List::default();
            let text = format!("Link {outputs}");
            output.set(package, "LinkDesc", Value::Str(text));
            output.set(package, "bHasImpulse", Value::Bool(false));
            output.set(package, "bDisabled", Value::Bool(false));
            output.set(package, "LinkAction", Value::Name(Name::new("None", 0)));
            output.set(package, "LinkedOp", Value::Object(0));
            output.set(package, "ActivateDelay", Value::Float(0.0));
            let start = input(package, set);
            output.set_array(package, "Links", object::Body::List(vec![start]));
            list.items_mut("OutputLinks")
                .ok_or("its archive has no switch")?
                .push(output);
            let count = list.int("LinkCount").unwrap_or(0) + 1;
            list.set(package, "LinkCount", Value::Int(count));
            Ok(())
        })?;
        let plot = object::copy(package, plot_like)?;
        join(package, plot, archive)?;
        object::set(package, plot, "m_nIndex", Value::Int(status))?;
        object::set(package, plot, "m_sRefName", Value::Str(name))?;
        object::change(package, set, |package, list| {
            let links = list
                .items_mut("VariableLinks")
                .and_then(|links| links.first_mut());
            links.ok_or("its archive sets nothing")?.set_objects(
                package,
                "LinkedVariables",
                &[plot],
            );
            Ok(())
        })?;
    }
    link(package, mark.last, after_mark)?;
    link(package, display.last, after_display)
}
