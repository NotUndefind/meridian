//! Découpe d'un script SQL en instructions (positions en unités UTF-16).

use serde::Serialize;

use crate::store::Engine;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatementSpan {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

fn est_mot(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Tag d'une quote dollar PG commençant en `i` (`$tag$`), `None` si ce n'en est pas une.
fn tag_dollar(chars: &[char], i: usize) -> Option<usize> {
    let mut j = i + 1;
    if j < chars.len() && (chars[j].is_alphabetic() || chars[j] == '_') {
        while j < chars.len() && est_mot(chars[j]) {
            j += 1;
        }
    }
    (j < chars.len() && chars[j] == '$').then_some(j)
}

/// État de l'instruction en cours de lecture.
#[derive(Default)]
struct Courante {
    debut: Option<usize>,
    fin: usize,
    a_du_sql: bool,
    mots: Vec<String>,
    profondeur_case: usize,
}

impl Courante {
    fn mot(&mut self, m: String) {
        match m.as_str() {
            "CASE" => self.profondeur_case += 1,
            "END" if self.profondeur_case > 0 => {
                self.profondeur_case -= 1;
                self.mots.push("CASE_END".into());
                return;
            }
            _ => {}
        }
        self.mots.push(m);
    }

    /// Corps de bloc (trigger SQLite, `BEGIN ATOMIC` PG) : seul `END;` ferme l'instruction.
    fn dans_un_bloc(&self, engine: Engine) -> bool {
        let m = &self.mots;
        match engine {
            Engine::Sqlite => {
                let mut it = m.iter().map(String::as_str);
                it.next() == Some("CREATE")
                    && matches!(it.next(), Some("TEMP" | "TEMPORARY" | "TRIGGER"))
                    && (m[1] == "TRIGGER" || m.get(2).map(String::as_str) == Some("TRIGGER"))
            }
            Engine::Postgres => m.windows(2).any(|w| w[0] == "BEGIN" && w[1] == "ATOMIC"),
            Engine::MySql => false,
        }
    }

    fn peut_couper(&self, engine: Engine) -> bool {
        !self.dans_un_bloc(engine)
            || (self.profondeur_case == 0 && self.mots.last().map(String::as_str) == Some("END"))
    }
}

/// `start`/`end` en unités UTF-16 ; `text` = instruction sans espaces autour ni `;` final.
/// `[start, end)` couvre exactement `text` dans le script.
pub fn split_statements(engine: Engine, sql: &str) -> Vec<StatementSpan> {
    let chars: Vec<char> = sql.chars().collect();
    let n = chars.len();
    // décalage UTF-16 de chaque caractère (n + 1 entrées)
    let mut u16s = Vec::with_capacity(n + 1);
    let mut acc = 0;
    for c in &chars {
        u16s.push(acc);
        acc += c.len_utf16();
    }
    u16s.push(acc);

    let mut out = Vec::new();
    let mut cur = Courante::default();
    let mut i = 0;

    let emettre = |cur: &mut Courante, out: &mut Vec<StatementSpan>| {
        if let (true, Some(d)) = (cur.a_du_sql, cur.debut) {
            out.push(StatementSpan {
                start: u16s[d],
                end: u16s[cur.fin],
                text: chars[d..cur.fin].iter().collect(),
            });
        }
        *cur = Courante::default();
    };

    while i < n {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == ';' && cur.peut_couper(engine) {
            emettre(&mut cur, &mut out);
            i += 1;
            continue;
        }
        if cur.debut.is_none() {
            cur.debut = Some(i);
        }
        let suivant = chars.get(i + 1).copied();
        // commentaires : ne comptent pas comme du SQL. En MySQL, `--` n'ouvre un
        // commentaire que suivi d'un blanc ou de la fin (`1--1` vaut 1 - -1).
        let tiret_tiret = c == '-'
            && suivant == Some('-')
            && (engine != Engine::MySql
                || matches!(chars.get(i + 2), None | Some(' ' | '\t' | '\n' | '\r')));
        let commentaire_ligne = tiret_tiret || (c == '#' && engine == Engine::MySql);
        if commentaire_ligne {
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            cur.fin = i;
            continue;
        }
        if c == '/' && suivant == Some('*') {
            // `/*! … */` (et `/*M! … */` MariaDB) : commentaire exécuté par MySQL.
            if engine == Engine::MySql
                && (chars.get(i + 2) == Some(&'!')
                    || (chars.get(i + 2) == Some(&'M') && chars.get(i + 3) == Some(&'!')))
            {
                cur.a_du_sql = true;
            }
            let mut profondeur = 1;
            i += 2;
            while i < n && profondeur > 0 {
                if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    profondeur -= 1;
                    i += 2;
                } else if engine == Engine::Postgres
                    && chars[i] == '/'
                    && chars.get(i + 1) == Some(&'*')
                {
                    profondeur += 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            cur.fin = i;
            continue;
        }
        cur.a_du_sql = true;
        match c {
            '\'' | '"' | '`' if c != '`' || engine != Engine::Postgres => {
                let echappe = match engine {
                    Engine::MySql => c != '`',
                    Engine::Postgres => {
                        c == '\''
                            && i > 0
                            && matches!(chars[i - 1], 'e' | 'E')
                            && (i < 2 || !est_mot(chars[i - 2]))
                    }
                    Engine::Sqlite => false,
                };
                i += 1;
                while i < n {
                    if echappe && chars[i] == '\\' {
                        i += 2;
                    } else if chars[i] == c {
                        if chars.get(i + 1) == Some(&c) {
                            i += 2; // quote doublée
                        } else {
                            i += 1;
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                i = i.min(n);
                cur.fin = i;
            }
            // Identifiant SQLite entre crochets, sans échappement.
            '[' if engine == Engine::Sqlite => {
                while i < n && chars[i] != ']' {
                    i += 1;
                }
                i = (i + 1).min(n);
                cur.fin = i;
            }
            '$' if engine == Engine::Postgres && (i == 0 || !est_mot(chars[i - 1])) => {
                match tag_dollar(&chars, i) {
                    Some(j) => {
                        let tag: Vec<char> = chars[i..=j].to_vec();
                        i = j + 1;
                        while i < n && chars[i..].get(..tag.len()) != Some(&tag[..]) {
                            i += 1;
                        }
                        i = (i + tag.len()).min(n);
                    }
                    None => i += 1,
                }
                cur.fin = i;
            }
            _ if est_mot(c) => {
                let d = i;
                while i < n && est_mot(chars[i]) {
                    i += 1;
                }
                cur.mot(chars[d..i].iter().collect::<String>().to_uppercase());
                cur.fin = i;
            }
            _ => {
                i += 1;
                cur.fin = i;
            }
        }
    }
    emettre(&mut cur, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(engine: Engine, sql: &str) -> Vec<String> {
        split_statements(engine, sql)
            .into_iter()
            .map(|s| s.text)
            .collect()
    }

    #[test]
    fn splits_on_semicolons_and_trims() {
        assert_eq!(
            texts(Engine::Postgres, " SELECT 1 ;\n\nSELECT 2;  "),
            ["SELECT 1", "SELECT 2"]
        );
        assert_eq!(texts(Engine::Sqlite, "SELECT 1"), ["SELECT 1"]); // dernier sans `;`
    }
    #[test]
    fn empty_and_comment_only_statements_are_skipped() {
        assert_eq!(
            texts(Engine::Postgres, ";;  -- rien\n; /* x */ ;SELECT 1;"),
            ["SELECT 1"]
        );
    }
    #[test]
    fn semicolons_inside_literals_do_not_split() {
        let sql = "SELECT 'a;b', \"c;d\" -- e;f\n/* g;h */ FROM t; SELECT 2";
        assert_eq!(texts(Engine::Postgres, sql).len(), 2);
        assert_eq!(
            texts(Engine::Postgres, "SELECT 'it''s;'; SELECT 2").len(),
            2
        );
    }
    #[test]
    fn pg_dollar_quotes() {
        let f = "CREATE FUNCTION f() RETURNS int AS $body$ SELECT 1; $body$ LANGUAGE sql";
        assert_eq!(
            texts(Engine::Postgres, &format!("{f}; SELECT 2")),
            [f, "SELECT 2"]
        );
        assert_eq!(
            texts(Engine::Postgres, "DO $$ BEGIN PERFORM 1; END $$; SELECT 2").len(),
            2
        );
        assert_eq!(texts(Engine::Postgres, "SELECT $1; SELECT 2").len(), 2); // $1 n'ouvre rien
        assert_eq!(
            texts(Engine::Postgres, "SELECT E'a\\';b'; SELECT 2").len(),
            2
        );
    }
    #[test]
    fn pg_begin_atomic_body() {
        let f = "CREATE FUNCTION f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT 1; SELECT 2; END";
        assert_eq!(
            texts(Engine::Postgres, &format!("{f}; SELECT 3")),
            [f, "SELECT 3"]
        );
    }
    #[test]
    fn mysql_backslash_hash_and_backticks() {
        assert_eq!(texts(Engine::MySql, r"SELECT 'a\';b'; SELECT 2").len(), 2);
        assert_eq!(
            texts(Engine::MySql, "SELECT 1 # c;d\n; SELECT `x;y`").len(),
            2
        );
        // En PG, `#` n'est pas un commentaire et `\` n'échappe pas dans '…'.
        assert_eq!(texts(Engine::Postgres, r"SELECT 'a\'; SELECT 2").len(), 2);
    }
    #[test]
    fn sqlite_trigger_body() {
        let t = "CREATE TEMP TRIGGER tr AFTER INSERT ON a BEGIN UPDATE b SET n = n + 1; DELETE FROM c; END";
        assert_eq!(
            texts(Engine::Sqlite, &format!("{t};\nSELECT 1")),
            [t, "SELECT 1"]
        );
    }
    #[test]
    fn case_end_inside_trigger_body_does_not_close_it() {
        let t = "CREATE TRIGGER tr AFTER INSERT ON a BEGIN UPDATE b SET n = CASE WHEN 1 THEN 2 END; DELETE FROM c; END";
        assert_eq!(
            texts(Engine::Sqlite, &format!("{t}; SELECT 1")),
            [t, "SELECT 1"]
        );
    }
    #[test]
    fn unterminated_literal_runs_to_the_end() {
        assert_eq!(
            texts(Engine::Postgres, "SELECT 'abc; SELECT 2"),
            ["SELECT 'abc; SELECT 2"]
        );
    }
    #[test]
    fn offsets_are_utf16() {
        let sql = "SELECT 'é😀';\nSELECT 2";
        let spans = split_statements(Engine::Postgres, sql);
        let utf16: Vec<u16> = sql.encode_utf16().collect();
        for s in &spans {
            assert_eq!(String::from_utf16(&utf16[s.start..s.end]).unwrap(), s.text);
        }
        assert_eq!(spans[1].start, 14); // 7 + `'` + é (1) + 😀 (2) + `';` + `\n`
    }
    #[test]
    fn sqlite_bracket_identifiers() {
        assert_eq!(
            texts(Engine::Sqlite, "SELECT [a;b] FROM t; SELECT 2"),
            ["SELECT [a;b] FROM t", "SELECT 2"]
        );
    }
    #[test]
    fn mysql_executable_comments_are_sql() {
        assert_eq!(
            texts(
                Engine::MySql,
                "/*!40101 SET NAMES utf8 */;\n/*M!100100 SET x = 1 */; SELECT 1"
            ),
            [
                "/*!40101 SET NAMES utf8 */",
                "/*M!100100 SET x = 1 */",
                "SELECT 1"
            ]
        );
        // Un commentaire ordinaire reste ignoré.
        assert_eq!(texts(Engine::MySql, "/* x */; SELECT 1"), ["SELECT 1"]);
    }
    #[test]
    fn mysql_double_dash_needs_a_space() {
        assert_eq!(
            texts(Engine::MySql, "SELECT 1--1; SELECT 2"),
            ["SELECT 1--1", "SELECT 2"]
        );
        assert_eq!(
            texts(Engine::MySql, "SELECT 1 -- c;d\n; SELECT 2\n--\tx;\n--"),
            ["SELECT 1 -- c;d", "SELECT 2\n--\tx;\n--"]
        );
        // Ailleurs, `--` ouvre toujours un commentaire.
        assert_eq!(texts(Engine::Postgres, "SELECT 1--1;\n; SELECT 2").len(), 2);
    }
    #[test]
    fn leading_comment_is_part_of_the_statement() {
        assert_eq!(
            texts(Engine::Postgres, "-- hi\nSELECT 1;"),
            ["-- hi\nSELECT 1"]
        );
    }
}
