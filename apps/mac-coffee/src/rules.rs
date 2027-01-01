//! What a view of a database leaves out, and what it sorts by.

use coffee::*;
use quire_core::database::{Database, Filter, PropertyKind, Sort, Test, View as Shown, operands, toggled};

use crate::ask::{self, Asks, Choice, Picked};
use crate::library::Library;
use crate::look::{self, Look};

pub struct Rules {
    pub library: Entity<Library>,
    pub database: String,
    pub view: String,
    pub sorts: bool,
    /// What it is shown in, once that is there.
    pub id: Option<PopoverId>,
}

/// Of filters, and of sorts, which say less.
const WIDTHS: [f32; 2] = [470., 384.];
/// At its tallest. Beyond that it scrolls.
const HEIGHT: f32 = 330.;

/// As much room as this many lines take, with the button below them.
fn height(lines: usize) -> f32 {
    (lines as f32 * 34. + 58.).min(HEIGHT)
}

pub fn ask(rules: Rules, place: Rect, cx: &mut Cx) {
    let width = WIDTHS[usize::from(rules.sorts)];
    let rules = cx.new(rules);
    let id = cx.popover(Popover::new(place, Edge::Bottom).size(width, height(0)), rules);
    rules.update(cx, |rules, _| rules.id = Some(id));
}

/// What a rule is to compare with. Of a property with options that is only what is still one of them: it can have
/// been of another kind when the rule was made.
fn known<'a>(operand: &'a str, kind: &PropertyKind) -> Vec<&'a str> {
    let is_known = |one: &&str| kind.options().is_none_or(|options| options.iter().any(|option| option.name == **one));
    operands(operand).filter(|one| !one.is_empty()).filter(is_known).collect()
}

/// The rules of a filter, however they go together.
fn rules_of(filter: &Filter) -> &[Filter] {
    match filter {
        Filter::All(rules) | Filter::Any(rules) => rules,
        one => std::slice::from_ref(one),
    }
}

/// The same to change, for which it has to be a list.
fn rules_mut(filter: &mut Filter) -> &mut Vec<Filter> {
    if !matches!(filter, Filter::All(_) | Filter::Any(_)) {
        *filter = Filter::All(vec![std::mem::take(filter)]);
    }
    match filter {
        Filter::All(rules) | Filter::Any(rules) => rules,
        _ => unreachable!("it was made a list just now"),
    }
}

impl Rules {
    fn change(&self, cx: &mut Cx, change: impl FnOnce(&mut Shown)) {
        self.library.update(cx, |library, _| {
            library.change(&self.database, "change the view", |workspace| {
                workspace.update_database(&self.database, |database| {
                    if let Some(view) = database.views.iter_mut().find(|view| view.id == self.view) {
                        change(view);
                    }
                })
            });
            library.round += 1;
        });
    }

    fn change_rule(&self, index: usize, cx: &mut Cx, change: impl FnOnce(&mut String, &mut Test, &mut String)) {
        self.change(cx, |view| {
            if let Some(Filter::Rule { property, test, operand }) = rules_mut(&mut view.filter).get_mut(index) {
                change(property, test, operand);
            }
        });
    }

    fn draw_rule(&self, index: usize, rule: &Filter, database: &Database, look: Look) -> Node {
        let away = look::small_button("minus.circle", "Remove", look)
            .on_click(move |this: &mut Rules, _, cx| this.change(cx, |view| drop(rules_mut(&mut view.filter).remove(index))));
        let line = row().h(32).gap(6).items_center();
        let Filter::Rule { property, test, operand } = rule else {
            let says = match rule {
                Filter::Expression(source) => Filter::in_words(source),
                other => format!("A group of {} rules", rules_of(other).len()),
            };
            return line.child(text(says).size(12.5).color(look.secondary()).grow().truncate()).child(away);
        };
        let names: Vec<&str> = database.properties.iter().map(|one| database.label(one)).collect();
        let at = database.properties.iter().position(|one| one.id == *property);
        let ids: Vec<String> = database.properties.iter().map(|one| one.id.clone()).collect();
        let firsts: Vec<Test> = database.properties.iter().map(|one| Test::for_kind(&one.kind)[0]).collect();
        let which = native::popup(&names, at.unwrap_or(names.len())).key(format!("which{index}")).w(130).h(24).on_change(
            move |this: &mut Rules, e, cx| {
                let at = e.value as usize;
                if let (Some(id), Some(first)) = (ids.get(at), firsts.get(at)) {
                    this.change_rule(index, cx, |property, test, operand| {
                        (*property, *test) = (id.clone(), *first);
                        operand.clear();
                    });
                }
            },
        );
        let kind = at.map_or(&PropertyKind::Text, |at| &database.properties[at].kind);
        let tests = Test::for_kind(kind);
        let names: Vec<&str> = tests.iter().map(|test| test.label(kind)).collect();
        let at = tests.iter().position(|one| one == test).unwrap_or(0);
        let how = native::popup(&names, at).key(format!("how{index}")).w(130).h(24).on_change(
            move |this: &mut Rules, e, cx| {
                if let Some(chosen) = tests.get(e.value as usize) {
                    this.change_rule(index, cx, |_, test, _| *test = *chosen);
                }
            },
        );
        let what = test.needs_operand().then(|| match kind {
            PropertyKind::Checkbox => native::popup(&["Unticked", "Ticked"], usize::from(operand == "true"))
                .key(format!("what{index}"))
                .w(130)
                .h(24)
                .on_change(move |this: &mut Rules, e, cx| {
                    let on = if e.value > 0. { "true" } else { "false" };
                    this.change_rule(index, cx, |_, _, operand| *operand = on.into());
                }),
            _ if kind.options().is_some() || matches!(kind, PropertyKind::Relation { .. }) => {
                let own = kind.clone();
                let several = test.takes_several();
                let says = known(operand, kind);
                let says = match (says.is_empty(), kind) {
                    // One that fits nothing is still told of, as it may be why there are no rows.
                    (true, _) if operand.is_empty() => "Choose…".to_owned(),
                    (true, _) => operands(operand).collect::<Vec<_>>().join(", "),
                    (_, PropertyKind::Relation { .. }) => format!("{} chosen", says.len()),
                    _ => says.join(", "),
                };
                // As the pop-up buttons beside it, though what opens is a list to pick several from.
                let says = text(says).size(13).color(look.label()).grow().truncate();
                let arrows = look::sign("chevron.up.chevron.down", 12., look.label());
                button(row().w_full().gap(4).items_center().child(says).child(arrows))
                    .key(format!("what{index}"))
                    .w(130)
                    .h(24)
                    .px(8)
                    .rounded(6)
                    .items_center()
                    .bg(look.label().alpha(0.085))
                    .hover(move |node| node.bg(look.label().alpha(0.11)))
                    .active(move |node| node.bg(look.label().alpha(0.14)))
                    .on_click(move |this: &mut Rules, _, cx| this.choose(index, own.clone(), several, cx))
            }
            _ => native::field(operand).key(format!("what{index}")).w(130).h(22).on_change(
                move |this: &mut Rules, e, cx| {
                    let typed = e.text.trim().to_owned();
                    this.change_rule(index, cx, |_, _, operand| *operand = typed);
                },
            ),
        });
        line.child(which).child(how).child(what).child(spacer()).child(away)
    }

    fn choose(&mut self, index: usize, kind: PropertyKind, several: bool, cx: &mut Cx) {
        let place = cx.anchor(&format!("what{index}")).unwrap_or(Rect::new(0., 0., 1., 1.));
        let (library, me): (_, Entity<Rules>) = (self.library, cx.entity());
        let own = kind.clone();
        let (database, view) = (self.database.clone(), self.view.clone());
        let find = move |typed: &str, cx: &mut Cx| {
            let workspace = &library.read(cx).workspace;
            let view = workspace.node(&database).and_then(|node| node.database.as_ref()?.view(&view));
            let chosen: Vec<String> = match view.and_then(|view| rules_of(&view.filter).get(index)) {
                Some(Filter::Rule { operand, .. }) => operands(operand).map(str::to_owned).collect(),
                _ => Vec::new(),
            };
            let typed = typed.to_lowercase();
            let all: Vec<Choice> = match &kind {
                PropertyKind::Relation { database } => {
                    let rows = workspace.rows(database).filter(|row| row.title.to_lowercase().contains(&typed));
                    let rows = rows.take(200).map(|row| Choice {
                        id: row.id.clone(),
                        title: row.title.clone(),
                        sign: "doc.text".into(),
                        on: chosen.contains(&row.id),
                        ..Choice::default()
                    });
                    rows.collect()
                }
                kind => {
                    let options = kind.options().into_iter().flatten();
                    let options = options.filter(|option| option.name.to_lowercase().contains(&typed));
                    let options = options.map(|option| Choice {
                        id: option.name.clone(),
                        title: option.name.clone(),
                        color: Some(option.color),
                        on: chosen.contains(&option.name),
                        ..Choice::default()
                    });
                    options.collect()
                }
            };
            all
        };
        let asks = Asks { hint: "Find one", makes: None, several };
        ask::list(place, asks, cx, find, move |picked, cx| {
            if let Picked::One(name) = picked {
                me.update(cx, |this, cx| {
                    this.change_rule(index, cx, |_, _, operand| {
                        let list = known(operand, &own).join("\n");
                        *operand = if several { toggled(&list, &name) } else { name };
                    });
                });
            }
        });
    }

    fn draw_sort(&self, index: usize, sort: &Sort, database: &Database, look: Look) -> Node {
        let names: Vec<&str> = database.properties.iter().map(|one| database.label(one)).collect();
        let at = database.properties.iter().position(|one| one.id == sort.property).unwrap_or(names.len());
        let ids: Vec<String> = database.properties.iter().map(|one| one.id.clone()).collect();
        let change = move |this: &mut Rules, cx: &mut Cx, change: &dyn Fn(&mut Sort)| {
            this.change(cx, |view| view.sorts.get_mut(index).into_iter().for_each(change));
        };
        row()
            .h(32)
            .gap(6)
            .items_center()
            .child(native::popup(&names, at).key(format!("sort{index}")).w(180).h(24).on_change(
                move |this: &mut Rules, e, cx| {
                    if let Some(id) = ids.get(e.value as usize) {
                        change(this, cx, &|sort| sort.property = id.clone());
                    }
                },
            ))
            .child(
                native::popup(&["Ascending", "Descending"], usize::from(sort.descending))
                    .key(format!("order{index}"))
                    .w(130)
                    .h(24)
                    .on_change(move |this: &mut Rules, e, cx| change(this, cx, &|sort| sort.descending = e.value > 0.)),
            )
            .child(spacer())
            .child(
                look::small_button("minus.circle", "Remove", look)
                    .on_click(move |this: &mut Rules, _, cx| this.change(cx, |view| drop(view.sorts.remove(index)))),
            )
    }
}

impl View for Rules {
    fn render(&mut self, cx: &mut Cx) -> Node {
        let look = Look::of(cx);
        let database = self.library.read(cx).workspace.node(&self.database).and_then(|node| node.database.clone());
        let Some((database, view)) = database.and_then(|own| Some((own.clone(), own.view(&self.view)?.clone()))) else {
            return col().w(WIDTHS[0]).h(height(0));
        };
        let first = database.properties.first().map(|one| (one.id.clone(), Test::for_kind(&one.kind)[0]));
        let sorts = self.sorts;
        let add = button(
            row()
                .gap(5)
                .items_center()
                .child(look::sign("plus", 14., look.accent))
                .child(text(if sorts { "Add Sort" } else { "Add Filter" }).size(13).color(look.accent)),
        )
        .h(30)
        .self_start()
        .on_click(move |this: &mut Rules, _, cx| {
            if let Some((property, test)) = first.clone() {
                this.change(cx, |view| match sorts {
                    true => view.sorts.push(Sort { property, descending: false }),
                    false => rules_mut(&mut view.filter).push(Filter::Rule { property, test, operand: String::new() }),
                });
            }
        });
        let count = if sorts { view.sorts.len() } else { rules_of(&view.filter).len() };
        // With several filters there is a line that says how they go together.
        let lines = count + usize::from(!sorts && count > 1);
        let mut content = col().key("rules").w(WIDTHS[usize::from(sorts)]).h(height(lines)).p(14).gap(2).scroll_y().indicators();
        content = content.on_key("escape", |this: &mut Rules, _, cx| {
            if let Some(id) = this.id {
                cx.close_popover(id);
            }
        });
        if sorts {
            for (index, sort) in view.sorts.iter().enumerate() {
                content = content.child(self.draw_sort(index, sort, &database, look));
            }
        } else {
            let rules = rules_of(&view.filter);
            if rules.len() > 1 {
                let any = matches!(view.filter, Filter::Any(_));
                content = content.child(
                    row().h(32).gap(6).items_center().child(text("Show rows that fit").size(13).color(look.label())).child(
                        native::popup(&["all of these", "any of these"], usize::from(any)).key("how").w(130).h(24).on_change(
                            |this: &mut Rules, e, cx| {
                                this.change(cx, |view| {
                                    let rules = std::mem::take(rules_mut(&mut view.filter));
                                    view.filter = if e.value > 0. { Filter::Any(rules) } else { Filter::All(rules) };
                                });
                            },
                        ),
                    ),
                );
            }
            for (index, rule) in rules.iter().enumerate() {
                content = content.child(self.draw_rule(index, rule, &database, look));
            }
        }
        content.child(add)
    }
}

#[test]
fn what_is_no_option_any_more_is_left_out() {
    let yes = quire_core::database::Choice { name: "Yes".into(), color: None, stage: None };
    assert_eq!(known("false\nYes", &PropertyKind::Select { options: vec![yes] }), ["Yes"]);
    assert_eq!(known("false", &PropertyKind::Checkbox), ["false"]);
}

#[test]
fn a_single_rule_becomes_one_of_several() {
    let mut filter = Filter::Expression("a".into());
    assert_eq!(rules_of(&filter).len(), 1);
    rules_mut(&mut filter).push(Filter::Expression("b".into()));
    assert_eq!(filter, Filter::All(vec![Filter::Expression("a".into()), Filter::Expression("b".into())]));
}
