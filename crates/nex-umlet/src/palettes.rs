//! The elements to add to a diagram, in the groups UMLet has them in.

use crate::draw::pt;
use crate::file::{Diagram, Element};
use crate::Rect;

pub struct Palette {
    pub name: &'static str,
    draw: fn(&mut Sheet),
}

impl Palette {
    /// Its elements, laid out as a diagram.
    pub fn diagram(&self) -> Diagram {
        let mut s = Sheet(Vec::new());
        (self.draw)(&mut s);
        // what comes later is on top
        s.0.reverse();
        let mut d = Diagram::default();
        d.elements = s.0;
        d.fit();
        d
    }
}

pub const PALETTES: [Palette; 18] = [
    Palette {
        name: "UML Common Elements",
        draw: common,
    },
    Palette {
        name: "UML Class",
        draw: class,
    },
    Palette {
        name: "UML Use Case",
        draw: use_case,
    },
    Palette {
        name: "UML State Machine",
        draw: state,
    },
    Palette {
        name: "UML Activity",
        draw: activity,
    },
    Palette {
        name: "UML Activity - All in one",
        draw: activity_all,
    },
    Palette {
        name: "UML Sequence",
        draw: sequence,
    },
    Palette {
        name: "UML Sequence - All in one",
        draw: sequence_all,
    },
    Palette {
        name: "UML Structure and Deployment",
        draw: deployment,
    },
    Palette {
        name: "UML Composite Structure",
        draw: composite,
    },
    Palette {
        name: "UML Package",
        draw: package,
    },
    Palette {
        name: "UML Timing Diagram",
        draw: timing,
    },
    Palette {
        name: "Entity Relationship",
        draw: entities,
    },
    Palette {
        name: "Plots",
        draw: plots,
    },
    Palette {
        name: "Generic Colors",
        draw: colors,
    },
    Palette {
        name: "Generic Layers",
        draw: layers,
    },
    Palette {
        name: "Generic Text and Alignment",
        draw: alignment,
    },
    Palette {
        name: "Custom Drawings",
        draw: drawings,
    },
];

struct Sheet(Vec<Element>);

impl Sheet {
    /// An element by its id, where it is, how large, and its text.
    fn e(&mut self, id: &str, x: i32, y: i32, w: i32, h: i32, text: &str) {
        let r = Rect::new(x.into(), y.into(), w.into(), h.into());
        self.0.push(Element::new(id, r, text));
    }

    /// A relation through points.
    fn r(&mut self, points: &[(i32, i32)], text: &str) {
        let p: Vec<_> = points
            .iter()
            .map(|(x, y)| pt((*x).into(), (*y).into()))
            .collect();
        self.0.push(Element::relation(text, &p));
    }
}

fn common(s: &mut Sheet) {
    s.e("UMLClass", 0, 0, 110, 30, "Class");
    s.e("UMLClass", 120, 0, 120, 30, "/AbstractClass/");
    s.e(
        "UMLInterface",
        260,
        0,
        100,
        100,
        "Interface\n--\nOperation1\nOperation2",
    );
    s.e(
        "UMLClass",
        0,
        40,
        240,
        180,
        "<<Stereotype>>\nPackage::Class\n{Properties}\n--\n-id: Long\n_-shared: Long_\n--\n\
         #operation(i: int): int\n/+abstractOperation()/\n--\nResponsibilities\n-- one\n*-- two*",
    );
    s.e("UMLNote", 260, 110, 110, 50, "Note\nbg=yellow");
    s.e(
        "Text",
        260,
        170,
        110,
        50,
        "Text of its own,\nwithout a border",
    );
    s.r(&[(10, 240), (170, 240)], "lt=<<-");
    s.r(&[(200, 240), (360, 240)], "lt=<<.");
    s.r(&[(10, 260), (170, 260)], "lt=<-");
    s.r(&[(200, 260), (360, 260)], "lt=<.");
    s.r(&[(10, 280), (170, 280)], "lt=<<<<-");
    s.r(&[(200, 280), (360, 280)], "lt=<<<<<-");
    s.r(
        &[(10, 310), (170, 310)],
        "lt=-\nm1=0..n\nm2=0..1\nteaches to >",
    );
    s.r(&[(200, 310), (360, 310)], "lt=<.>\n<<stereotype>>");
    s.r(
        &[(10, 370), (360, 370)],
        "lt=-\nr1=role A\\nrole B\nm1=message A\\nmessage B\nr2=role C\nm2=message C\n\
         over the line\nand below it",
    );
    s.r(&[(40, 420), (170, 420)], "lt=[key]<-\nm2=1..5,6");
    s.e(
        "UMLObject",
        200,
        400,
        170,
        70,
        "_object: Class_\n--\nid = 36548\n[waiting]\nhalign=left",
    );
    s.e("UMLUseCase", 0, 450, 120, 40, "Use case");
    s.e(
        "UMLUseCase",
        0,
        550,
        120,
        40,
        "Another use case\nbg=light_gray",
    );
    s.r(&[(60, 550), (60, 490)], "lt=.>\n<<include>>");
    s.e("UMLActor", 140, 480, 60, 110, "Actor");
    s.e(
        "UMLPackage",
        220,
        490,
        150,
        70,
        "Package\n--\nContent\nbg=light_gray",
    );
    s.e("UMLClass", 220, 590, 70, 30, "Rose\nbg=pink");
    s.r(
        &[(290, 610), (330, 610), (330, 580), (260, 580), (260, 590)],
        "lt=<<-",
    );
}

fn class(s: &mut Sheet) {
    s.e("UMLClass", 0, 0, 110, 30, "Class");
    s.e("UMLClass", 120, 0, 120, 30, "/AbstractClass/");
    s.e("UMLClass", 250, 0, 120, 30, "ActiveClass\ntype=actclass");
    s.e(
        "UMLClass",
        0,
        40,
        210,
        170,
        "<<Stereotype>>\nPackage::Class\n{Properties}\n--\n-id: Long {composite}\n_-shared: Long_\n\
         --\n#operation(i: int): int\n/+abstractOperation()/\n--\nResponsibilities\n-- one",
    );
    s.e(
        "UMLClass",
        220,
        40,
        150,
        130,
        "Outer\n{innerclass\nInner\n--\nfield\ninnerclass}\n{innerclass\nAnother\ninnerclass}",
    );
    s.e(
        "UMLClass",
        220,
        180,
        150,
        60,
        "Template\n--\ntemplate=T: Type",
    );
    s.e("UMLClass", 0, 220, 110, 40, "Dashed\nborder\nlt=.");
    s.e("UMLInterface", 120, 220, 90, 80, "Interface\n--\nOperation");
    s.e("UMLNote", 220, 250, 150, 50, "Note");
    s.r(&[(10, 280), (110, 280)], "lt=<<-");
    s.r(&[(10, 300), (110, 300)], "lt=<<.");
    s.r(&[(10, 320), (170, 320)], "lt=<-");
    s.r(&[(200, 320), (360, 320)], "lt=<.");
    s.r(&[(10, 340), (170, 340)], "lt=<<<<<-");
    s.r(&[(200, 340), (360, 340)], "lt=<<<<-");
    s.r(
        &[(10, 370), (170, 370)],
        "lt=-\nm1=0..n\nm2=0..1\nteaches to >",
    );
    s.r(&[(200, 370), (360, 370)], "lt=-\nm1=3\nm2=1\n< taught by");
    s.r(&[(30, 410), (170, 410)], "lt=[key]->\nm1=0..n\nm2=0..1");
    s.r(&[(210, 420), (290, 420)], "lt=()-\nprovide");
    s.r(&[(300, 420), (360, 420)], "lt=)-\nrequire");
    s.r(
        &[(20, 440), (20, 570)],
        "lt=-\nm1=1\nr1=teacher\nm2=1..n\nr2=student\nteaches v",
    );
    s.e("UMLUseCase", 130, 450, 130, 40, "Collaboration\nlt=.");
    s.e("UMLClass", 280, 500, 70, 30, "Rose\nbg=pink");
    s.r(
        &[(280, 510), (250, 510), (250, 480), (310, 480), (310, 500)],
        "lt=->>",
    );
}

fn use_case(s: &mut Sheet) {
    s.e("UMLUseCase", 0, 0, 120, 40, "Use case");
    s.e("UMLActor", 130, 0, 60, 110, "Actor");
    s.e("UMLGeneric", 200, 0, 170, 100, "System\nhalign=left");
    s.r(&[(10, 60), (110, 60)], "lt=.>\n<<include>>");
    s.r(&[(10, 90), (110, 90)], "lt=.>\n<<extend>>");
    s.r(&[(10, 120), (110, 120)], "lt=->>");
    s.r(&[(10, 140), (110, 140)], "lt=-");
    s.e(
        "UMLUseCase",
        200,
        110,
        170,
        70,
        "Use case\n--\nextension points",
    );
    s.e(
        "UMLGeneric",
        0,
        160,
        190,
        70,
        "symbol=usecase\nUse case\n--\nextension points",
    );
    s.e("UMLNote", 200, 190, 100, 40, "Note\nbg=yellow");
    s.e(
        "UMLHierarchy",
        0,
        240,
        200,
        250,
        "type=Actor\nPerson\n\tCustomer\n\tEmployee\n\t\tManager",
    );
    s.e(
        "UMLHierarchy",
        210,
        240,
        310,
        210,
        "type=WorkProcess\nSell\n\tAdvise\n\tDeliver\n\tInvoice",
    );
}

fn state(s: &mut Sheet) {
    s.e("UMLSpecialState", 0, 0, 20, 20, "type=initial");
    s.e("UMLSpecialState", 30, 0, 20, 20, "type=final");
    s.e("UMLSpecialState", 60, 0, 20, 20, "type=flow_final");
    s.e("UMLSpecialState", 90, 0, 20, 20, "type=termination");
    s.e("UMLSpecialState", 120, 0, 20, 20, "type=history_shallow");
    s.e("UMLSpecialState", 150, 0, 20, 20, "type=history_deep");
    s.e("UMLSpecialState", 190, 0, 40, 40, "type=decision");
    s.r(&[(10, 40), (170, 40)], "lt=->\nevent [guard] / action");
    s.e("UMLState", 0, 60, 100, 40, "State");
    s.e(
        "UMLState",
        120,
        60,
        150,
        100,
        "Complex state\n--\nentry / start\n-.\nexit / stop",
    );
    s.e(
        "UMLState",
        0,
        170,
        130,
        60,
        "State with\nstates\nsymbol=substate",
    );
    s.e("UMLState", 180, 180, 90, 40, "State");
    s.r(
        &[(210, 220), (210, 250), (160, 250), (160, 200), (180, 200)],
        "lt=->",
    );
}

fn activity(s: &mut Sheet) {
    s.e("UMLState", 0, 0, 110, 40, "Action");
    s.e("UMLSyncBarHorizontal", 0, 50, 100, 20, "lw=5");
    s.e("UMLSyncBarVertical", 120, 0, 20, 70, "lw=5");
    s.e("UMLSpecialState", 0, 80, 40, 40, "type=decision");
    s.e("UMLSpecialState", 50, 90, 20, 20, "type=initial");
    s.e("UMLSpecialState", 80, 90, 20, 20, "type=final");
    s.e("UMLSpecialState", 110, 90, 20, 20, "type=flow_final");
    s.r(&[(10, 140), (130, 140)], "lt=->\n[guard]");
    s.e("UMLState", 0, 160, 120, 40, "Receive signal\ntype=receiver");
    s.e("UMLState", 0, 210, 120, 40, "Send signal\ntype=sender");
    s.e("UMLTimer", 10, 260, 100, 70, "Time signal");
    s.e("UMLObject", 0, 340, 110, 40, "Object");
    s.e("UMLSpecialState", 240, 0, 20, 20, "type=initial");
    s.r(&[(250, 20), (250, 40)], "lt=->");
    s.e("UMLState", 200, 40, 100, 40, "study\nbg=green");
    s.r(&[(250, 80), (250, 100)], "lt=->");
    s.e(
        "UMLSpecialState",
        230,
        100,
        40,
        40,
        "type=decision\nbg=yellow",
    );
    s.r(&[(250, 140), (250, 180)], "lt=->\n[passed]");
    s.r(
        &[(230, 120), (170, 120), (170, 60), (200, 60)],
        "lt=->\n[failed]",
    );
    s.e("UMLSyncBarHorizontal", 190, 170, 120, 20, "lw=5");
    s.r(&[(210, 180), (210, 220)], "lt=->");
    s.r(&[(290, 180), (290, 220)], "lt=->");
    s.e("UMLState", 160, 220, 90, 40, "pack\nbg=blue");
    s.e("UMLState", 260, 220, 90, 40, "call\ntype=sender\nbg=orange");
    s.r(&[(210, 260), (210, 290)], "lt=->");
    s.r(&[(290, 260), (290, 290)], "lt=->");
    s.e("UMLSyncBarHorizontal", 190, 280, 120, 20, "lw=5");
    s.r(&[(250, 290), (250, 330)], "lt=->");
    s.e("UMLSpecialState", 240, 330, 20, 20, "type=final");
}

fn activity_all(s: &mut Sheet) {
    s.e(
        "com.umlet.element.ActivityDiagramText",
        0,
        0,
        80,
        110,
        "title:short\nStart\n\nEnd",
    );
    s.e(
        "com.umlet.element.ActivityDiagramText",
        0,
        130,
        370,
        600,
        "title:Answer calls\nStart\nWait for\\a call\nWhile[more\\calls]\n\t[free]\n\tFork\n\t\tIf\n\
         \t\t\t[can help]\n\t\t\tHelp\n\n\t\t\t[cannot]\n\t\t\tPass on..\n\t\tEndIf\n\n\
         \t\tWrite down\n\tSync\n\n\t[busy]\n\tTake a number\n[no more calls]\nEnd",
    );
}

fn sequence(s: &mut Sheet) {
    s.e("UMLGeneric", 0, 0, 100, 30, "_:Instance_");
    s.r(&[(50, 30), (50, 80)], "lt=.");
    s.e("UMLGeneric", 120, 0, 20, 60, "bg=white");
    s.e("UMLSpecialState", 120, 70, 20, 20, "type=termination");
    s.r(&[(10, 110), (130, 110)], "lt=<<<-\ncall");
    s.r(&[(10, 140), (130, 140)], "lt=<.\nanswer");
    s.r(&[(10, 170), (130, 170)], "lt=<-\nmessage");
    s.e("UMLFrame", 0, 190, 150, 60, "alt\n--\n[guard]");
    s.e("UMLGeneric", 180, 0, 80, 30, "_:A_\nbg=orange");
    s.e("UMLGeneric", 290, 0, 80, 30, "_:B_\nbg=blue");
    s.r(&[(220, 30), (220, 60)], "lt=.");
    s.r(&[(330, 30), (330, 80)], "lt=.");
    s.e("UMLGeneric", 210, 60, 20, 100, "bg=yellow");
    s.e("UMLGeneric", 320, 80, 20, 60, "bg=yellow");
    s.r(&[(230, 80), (320, 80)], "lt=->>>\ncall");
    s.r(&[(320, 140), (230, 140)], "lt=.>\nanswer");
    s.r(&[(220, 160), (220, 250)], "lt=.");
    s.r(&[(330, 140), (330, 230)], "lt=.");
    s.r(&[(220, 230), (320, 230)], "lt=->\nmessage");
    s.e("UMLSpecialState", 320, 220, 20, 20, "type=termination");
}

fn sequence_all(s: &mut Sheet) {
    s.e(
        "UMLSequenceAllInOne",
        0,
        0,
        460,
        400,
        "title=Order\nobj=Customer~c ACTOR EXECUTION\nobj=Shop~s ACTIVE\nobj=Invoice~i CREATED_LATER\n\n\
         c->>>s : order; on=s\ns->>>s : check stock\ntick=\ncombinedFragment=alt~stock c i; s:[in stock]\n\
         s->i + : create\ns.>c : confirm\n..=stock; s:[sold out]\ns.>c : refuse; off=s\n--=stock\n\
         destroy=i",
    );
    s.e(
        "UMLSequenceAllInOne",
        0,
        560,
        320,
        300,
        "title=Parts\nautoTick=false\nobj=A~a | B~b\n\nfound->a\ntick=\na->b : message\n\
         tick=\nref=a b : another diagram\ntick=\nstateInvariant=a : ready\ncoregionStart=b\n\
         tick=\nb->lost\ntick=\ncoregionEnd=b\ntick=\ncontinuation=a b : goes on\ntick=",
    );
}

fn deployment(s: &mut Sheet) {
    s.e("UMLDeployment", 0, 0, 120, 60, "Node");
    s.e("UMLDeployment", 140, 0, 130, 60, "<<device>>\nServer");
    s.e(
        "UMLDeployment",
        0,
        70,
        270,
        90,
        "<<executionEnvironment>>\nName\nbg=blue",
    );
    s.e("UMLGeneric", 20, 110, 100, 40, "<<artifact>>\nName");
    s.e("UMLGeneric", 0, 170, 140, 70, "Component\nsymbol=component");
    s.e("UMLGeneric", 150, 170, 120, 70, "Artifact\nsymbol=artifact");
    s.e("UMLGeneric", 0, 250, 130, 40, "<<component>>\nName");
    s.r(&[(150, 270), (260, 270)], "lt=.>\n<<deploy>>");
    s.r(&[(10, 310), (120, 310)], "lt=-");
    s.r(&[(150, 310), (260, 310)], "lt=.>");
}

fn composite(s: &mut Sheet) {
    s.e("UMLGeneric", 0, 0, 200, 90, "Component\nsymbol=component");
    s.e("UMLGeneric", 0, 180, 200, 90, "Component\nsymbol=component");
    s.r(&[(30, 90), (30, 180)], "lt=[a]-[b]");
    s.r(&[(80, 90), (80, 180)], "lt=[=]-[<]");
    s.r(&[(120, 90), (120, 130)], "lt=[v]-()");
    s.r(&[(120, 180), (120, 130)], "lt=[^]-(");
    s.r(
        &[(200, 50), (240, 50), (240, 230), (200, 230)],
        "lt=[>]-[<]",
    );
    s.r(&[(160, 270), (160, 340)], "lt=[]->\n<<delegate>>");
    s.r(&[(20, 310), (110, 310)], "lt=()-");
    s.r(&[(20, 340), (110, 340)], "lt=)-");
    s.r(&[(20, 380), (110, 380)], "lt=(+)-");
    s.r(&[(150, 380), (240, 380)], "lt=[]-[]");
}

fn package(s: &mut Sheet) {
    s.e("UMLPackage", 0, 0, 110, 70, "Package");
    s.e(
        "UMLPackage",
        130,
        0,
        110,
        70,
        "Package\n--\nContent\nbg=light_gray",
    );
    s.e(
        "UMLPackage",
        0,
        80,
        110,
        70,
        "Package\n--\nClass 1\nClass 2\nhalign=left",
    );
    s.e("UMLPackage", 130, 80, 160, 110, "Outer\n--\n\nlayer=-1");
    s.e("UMLPackage", 150, 120, 100, 50, "Inner");
    s.r(&[(10, 180), (110, 180)], "lt=.>\n<<access>>");
    s.r(&[(10, 210), (110, 210)], "lt=.>\n<<import>>");
    s.r(&[(10, 240), (110, 240)], "lt=.>\n<<merge>>");
    s.r(&[(200, 280), (200, 220)], "lt=-(+)");
    s.e(
        "UMLHierarchy",
        0,
        260,
        180,
        230,
        "type=Package\nroot\n\tmodel\n\tview\n\t\tdialogs\n\t\tmenus\n\tcontroller",
    );
}

fn timing(s: &mut Sheet) {
    s.e(
        "UMLFrame",
        0,
        0,
        370,
        230,
        "Timing\nhalign=left\n--\n\nHigh\n\nLow\n\n--\nOn\n\nOff",
    );
    s.r(
        &[
            (80, 100),
            (160, 100),
            (160, 60),
            (270, 60),
            (270, 100),
            (360, 100),
        ],
        "lt=-",
    );
    s.r(
        &[
            (80, 190),
            (140, 190),
            (140, 150),
            (200, 150),
            (200, 190),
            (360, 190),
        ],
        "lt=-",
    );
    s.r(&[(140, 150), (160, 100)], "lt=->\nstart");
    s.r(&[(160, 40), (270, 40)], "lt=|<->|\n{20 .. 40 ms}");
}

fn entities(s: &mut Sheet) {
    s.e(
        "UMLClass",
        0,
        0,
        120,
        100,
        "Customer\n--\n_id_\nname\ncity\nbg=blue",
    );
    s.e(
        "UMLClass",
        250,
        0,
        120,
        100,
        "Order\n--\n_id_\ncustomer_id\ndate\nbg=green",
    );
    s.r(&[(120, 50), (250, 50)], "lt=|-<\nplaces");
    s.e("UMLClass", 0, 140, 100, 40, "Entity");
    s.e(
        "UMLSpecialState",
        140,
        120,
        90,
        80,
        "type=decision\nrelates",
    );
    s.e("UMLClass", 270, 140, 100, 40, "Entity");
    s.r(&[(100, 160), (140, 160)], "lt=-\nr1=1");
    s.r(&[(230, 160), (270, 160)], "lt=-\nr2=n");
    s.e("UMLUseCase", 0, 210, 100, 40, "attribute");
    s.e("UMLUseCase", 110, 210, 100, 40, "_key_");
    s.e("UMLUseCase", 220, 210, 110, 40, "derived\nlt=.");
    s.r(&[(10, 280), (110, 280)], "lt=|-|");
    s.r(&[(130, 280), (230, 280)], "lt=>o-|");
    s.r(&[(250, 280), (350, 280)], "lt=>|-||");
}

fn plots(s: &mut Sheet) {
    s.e(
        "PlotGrid",
        0,
        0,
        180,
        130,
        "data\na\tb\tc\n3\t7\t13\n\nplot type=bar\nfontsize=10",
    );
    s.e(
        "PlotGrid",
        190,
        0,
        180,
        130,
        "data\na\tb\tc\n3\t7\t13\n\nplot type=pie\nfontsize=10",
    );
    s.e(
        "PlotGrid",
        0,
        140,
        180,
        150,
        "data\n\ta\tb\tc\nx\t-6\t5.5\t18\ny\t3\t5\t1\n\nplot type=line\nfontsize=10",
    );
    s.e(
        "PlotGrid",
        190,
        140,
        180,
        150,
        "data\n\ta\tb\tc\nx\t-6\t5.5\t18\ny\t3\t5\t1\n\nplot type=scatter\nfontsize=10",
    );
    s.e(
        "PlotGrid",
        0,
        300,
        370,
        260,
        "fontsize=10\n// one table for several plots\ndata sales\nQ1\tQ2\tQ3\tQ4\n10\t14\t9\t17\n\n\
         grid.width=2\nplot type=bar data=sales\nplot type=line data=sales\n\
         plot type=pie data=sales colors=blue,orange,green,#884400\n\
         value.min=0\nvalue.max=20\naxis.value.list=0,10,20\nplot type=line data=sales",
    );
}

fn colors(s: &mut Sheet) {
    for (i, c) in crate::draw::COLORS.iter().enumerate() {
        let i = i as i32;
        s.e(
            "UMLClass",
            i % 3 * 125,
            i / 3 * 50,
            115,
            40,
            &format!("bg={c}\nstyle=noresize"),
        );
    }
    s.e("UMLClass", 125, 200, 115, 40, "bg=#3c7a00\nfg=#ff8800");
    s.e("UMLClass", 250, 200, 115, 40, "fg=red\nbg=none");
    s.e("UMLClass", 0, 250, 115, 40, "bg=red\ntransparency=0");
    s.e("UMLClass", 125, 250, 115, 40, "bg=red\ntransparency=50");
    s.e("UMLClass", 250, 250, 115, 40, "bg=red\ntransparency=90");
    for (i, l) in ["lt=-", "lt=.", "lt=.."].iter().enumerate() {
        s.e(
            "UMLClass",
            i as i32 * 125,
            300,
            115,
            40,
            &format!("{l}\nlw=2"),
        );
    }
    // each says how it is made
    for e in &mut s.0 {
        let said: Vec<&str> = e.text.lines().filter(|l| *l != "style=noresize").collect();
        let shown: Vec<String> = said.iter().map(|l| l.replacen('=', " = ", 1)).collect();
        e.text = format!("{}\n{}", shown.join("\n"), said.join("\n"));
    }
}

fn layers(s: &mut Sheet) {
    s.e(
        "UMLClass",
        0,
        0,
        130,
        70,
        "layer = 2\nhalign=left\nbg=red\ntransparency=0\nlayer=2",
    );
    s.e(
        "UMLClass",
        50,
        30,
        130,
        70,
        "layer = 1\nhalign=right\nbg=green\ntransparency=0\nlayer=1",
    );
    s.e(
        "UMLClass",
        90,
        60,
        130,
        70,
        "layer = 0\nhalign=right\nvalign=bottom\nbg=yellow\ntransparency=0",
    );
    s.e(
        "UMLClass",
        0,
        150,
        100,
        40,
        "in one\ngroup=1\nbg=light_gray",
    );
    s.e(
        "UMLClass",
        120,
        150,
        100,
        40,
        "group\ngroup=1\nbg=light_gray",
    );
}

fn alignment(s: &mut Sheet) {
    for (y, v) in ["top", "center", "bottom"].iter().enumerate() {
        for (x, h) in ["left", "center", "right"].iter().enumerate() {
            s.e(
                "UMLClass",
                x as i32 * 125,
                y as i32 * 90,
                115,
                80,
                &format!("{v}\n{h}\nvalign={v}\nhalign={h}"),
            );
        }
    }
    s.e(
        "UMLClass",
        0,
        270,
        180,
        110,
        "style=wordwrap\n*Lines that end by themselves*\n--\nThis text goes on in the next line where the \
         element ends.",
    );
    s.e(
        "UMLClass",
        190,
        270,
        180,
        60,
        "*As large as its text*\n--\nstyle = autoresize\nstyle=autoresize",
    );
    s.e(
        "Text",
        0,
        390,
        180,
        90,
        "*bold*\n/italic/\n_underlined_\n*/_all three_/*\n<<stereotype>>",
    );
    s.e("Text", 190, 390, 180, 40, "large text\nfontsize=24");
    s.e("Text", 190, 440, 180, 30, "small text\nfontsize=9");
}

fn drawings(s: &mut Sheet) {
    s.e(
        "UMLNote",
        0,
        0,
        120,
        70,
        "Note\ncustomelement=\ndrawArc(width-25,5,10,50,50,80,false) fg=red bg=red\n\
         drawCircle(width-20,40,3) fg=red bg=red",
    );
    s.e(
        "Text",
        140,
        0,
        100,
        80,
        "valign=center\nhalign=center\nDatabase\ncustomelement=\n\
         drawArc(0,0,width-1,20,0,360,true) bg=gray\ndrawArc(0,height-21,width-1,20,180,180,true)\n\
         drawLine(0,10,0,height-11)\ndrawLine(width-1,10,width-1,height-11)",
    );
    s.e(
        "UMLClass",
        260,
        0,
        110,
        80,
        "Double border\ncustomelement=\ndrawRectangle(4,4,width-8,height-8)",
    );
    for (i, (name, lines)) in [
        ("Boundary", "drawLine(20,50,30,50)\ndrawLine(20,30,20,70)"),
        ("Entity", "drawLine(30,70,70,70)"),
        ("Control", "drawLine(44,31,54,21)\ndrawLine(44,31,54,41)"),
    ]
    .iter()
    .enumerate()
    {
        s.e(
            "Text",
            i as i32 * 130,
            90,
            100,
            80,
            &format!("{name}\nhalign=center\ncustomelement=\ndrawCircle(50,50,20)\n{lines}"),
        );
    }
    s.e(
        "UMLClass",
        0,
        190,
        180,
        170,
        "_umletcode=\n// a drawing in code\nvar members = [\"-title\", \"-pages\", \"+open()\"];\n\
         drawText(\"Book\", width / 2, 20, center);\ndrawLine(0, 30, width, 30);\n\
         for (var i = 0; i < members.length; i++) {\n\tvar color = members[i][0] == '+' ? green : red;\n\
         \tdrawText(members[i], 20, 55 + i * 25, left, {fg: color});\n\
         \tdrawCircle(width - 20, 50 + i * 25, 6, {bg: color, lw: 2});\n}",
    );
    s.e(
        "UMLClass",
        190,
        190,
        180,
        170,
        "Shapes\ncustomelement=\ndrawRectangle(20,40,50,40) bg=blue lt=.\n\
         drawRectangleRound(100,40,50,40,10) bg=orange fg=red\ndrawEllipse(20,100,50,30) bg=cyan\n\
         drawArc(100,100,50,50,30,300,false) bg=yellow transparency=0\n\
         drawLine(10,155,width-10,155) lw=3 fg=magenta",
    );
}
