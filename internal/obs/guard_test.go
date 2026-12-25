package obs_test

import (
	"bytes"
	"fmt"
	"go/ast"
	"go/parser"
	"go/printer"
	"go/token"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
)

// The redactor makes safe what it can recognise: an id by its type or its 32 hex characters, an address by its shape, a
// secret by its key. TestNoLogCallGoesPastTheRedactor holds what it cannot, over every non-test file of internal/ and
// cmd/, by reading the source:
//
//   - message: a message is a constant. One built with fmt, a "+" on anything but literals, or an error's or a value's
//     own text puts data where no key describes it.
//   - logger: a logger comes from obs.NewLogger. slog.New on any handler but the discarding one, a slog handler, the
//     log package, and an http.Server without an ErrorLog all write past the redactor.
//   - value: free text under a key that announces it (freeTextKeys) is a literal, or is allowed below with a reason.
//
// It does not see types, so it does not catch: a message or a value that reached the call through a variable, a field or a
// function whose name says nothing; free text under a key not in freeTextKeys, "err" and "error" above all (an error's
// text is masked and cut by the handler, but a title or a name inside it stays); a struct with a secret in it; or a
// message handed to a wrapper not named in messageArg. An *_id key needs no rule: the handler cuts its value.
//
// testdata/log-guard.allow holds the exceptions, one per line with its reason. A line that matches nothing fails too.
func TestNoLogCallGoesPastTheRedactor(t *testing.T) {
	root := filepath.Join("..", "..")
	found := map[string][]string{} // finding -> where
	for _, dir := range []string{"internal", "cmd"} {
		err := filepath.WalkDir(filepath.Join(root, dir), func(path string, d fs.DirEntry, err error) error {
			if err != nil {
				return err
			}
			rel, _ := filepath.Rel(root, path)
			rel = filepath.ToSlash(rel)
			if d.IsDir() {
				if guardSkips[rel] || d.Name() == "testdata" {
					return filepath.SkipDir
				}
				return nil
			}
			if !strings.HasSuffix(rel, ".go") || strings.HasSuffix(rel, "_test.go") {
				return nil
			}
			src, err := os.ReadFile(path)
			if err != nil {
				return err
			}
			for _, f := range guardFile(t, rel, src) {
				key := rel + " " + f.what
				found[key] = append(found[key], fmt.Sprintf("%s:%d", rel, f.line))
			}
			return nil
		})
		if err != nil {
			t.Fatal(err)
		}
	}
	allow, err := os.ReadFile(filepath.Join("testdata", "log-guard.allow"))
	if err != nil {
		t.Fatal(err)
	}
	for n, line := range strings.Split(string(allow), "\n") {
		if line = strings.TrimSpace(line); line == "" || line[0] == '#' {
			continue
		}
		entry, reason, _ := strings.Cut(line, " # ")
		entry = strings.TrimSpace(entry)
		if strings.TrimSpace(reason) == "" {
			t.Errorf("log-guard.allow:%d: no reason: %s", n+1, line)
		}
		if _, ok := found[entry]; !ok {
			t.Errorf("log-guard.allow:%d matches no log call any more; remove it: %s", n+1, entry)
		}
		delete(found, entry)
	}
	var left []string
	for what, at := range found {
		left = append(left, fmt.Sprintf("%s: %s", strings.Join(at, ", "), what))
	}
	slices.Sort(left)
	for _, l := range left {
		t.Error(l)
	}
	if len(left) > 0 {
		t.Log("the redactor cannot make these safe: see TestNoLogCallGoesPastTheRedactor's comment for the rule and testdata/log-guard.allow for an exception")
	}
}

// guardSkips are test tools: nothing an operator runs.
var guardSkips = map[string]bool{
	"internal/obs": true, "internal/testsupport": true, "internal/dillad/dilladtest": true, "internal/sfu/sfutest": true,
	"cmd/dilla-testhost": true, "cmd/dilla-loadrig": true, "cmd/dilla-mediabot": true, "cmd/dilla-tlsproxy": true,
}

// freeTextKeys are the last words of a key whose value is text someone wrote or an address, a name or a place.
var freeTextKeys = []string{"email", "addr", "address", "ip", "url", "path", "file", "files", "name", "username", "title", "reason", "text",
	"body", "subject", "issuer", "query", "input", "stderr", "stdout"}

// messageArg is the place of the message in each logging method and wrapper.
var messageArg = map[string]int{"Debug": 0, "Info": 0, "Warn": 0, "Error": 0, "DebugContext": 1, "InfoContext": 1, "WarnContext": 1,
	"ErrorContext": 1, "Log": 2, "LogAttrs": 2, "logf": 1, "logCtx": 1, "fail": 2, "refuse": 0, "warn": 0, "warnOverflow": 0}

type finding struct {
	line int
	what string
}

func guardFile(t *testing.T, name string, src []byte) []finding {
	t.Helper()
	fset := token.NewFileSet()
	file, err := parser.ParseFile(fset, name, src, parser.SkipObjectResolution)
	if err != nil {
		t.Fatal(err)
	}
	show := func(n ast.Node) string {
		var b bytes.Buffer
		if err := printer.Fprint(&b, token.NewFileSet(), n); err != nil {
			t.Fatal(err)
		}
		return strings.Join(strings.Fields(b.String()), " ")
	}
	var out []finding
	add := func(n ast.Node, rule, what string) {
		out = append(out, finding{fset.Position(n.Pos()).Line, rule + ": " + what})
	}
	imported := map[string]string{} // the file's name for a package -> its path
	for _, im := range file.Imports {
		path, _ := strconv.Unquote(im.Path.Value)
		local := path[strings.LastIndexByte(path, '/')+1:]
		if im.Name != nil {
			local = im.Name.Name
		}
		imported[local] = path
		if path == "log" {
			add(im, "logger", `import "log"`)
		}
	}
	pkgCall := func(e ast.Expr, path string) string { // the function's name when e is <path>.<name>
		if s, ok := e.(*ast.SelectorExpr); ok {
			if x, ok := s.X.(*ast.Ident); ok && imported[x.Name] == path {
				return s.Sel.Name
			}
		}
		return ""
	}
	values := func(args []ast.Expr) { // "key", value pairs, slog.Attr calls between them
		for i := 0; i < len(args); i++ {
			key, ok := stringLit(args[i])
			if !ok {
				if _, isCall := args[i].(*ast.CallExpr); isCall {
					continue // a slog.Attr, looked at on its own
				}
				i++ // a key that is not a literal
				continue
			}
			if i++; i < len(args) && isFreeText(key) && !isLiteral(args[i]) {
				add(args[i], "value", key+"="+show(args[i]))
			}
		}
	}
	ast.Inspect(file, func(n ast.Node) bool {
		switch n := n.(type) {
		case *ast.CompositeLit:
			if pkgCall(n.Type, "net/http") == "Server" && !hasField(n, "ErrorLog") {
				add(n, "logger", "http.Server without ErrorLog")
			}
			if a, ok := n.Type.(*ast.ArrayType); ok && show(a) == "[]any" {
				values(n.Elts)
			}
		case *ast.CallExpr:
			if id, ok := n.Fun.(*ast.Ident); ok && id.Name == "append" && len(n.Args) > 1 {
				values(n.Args[1:])
			}
			switch fn := pkgCall(n.Fun, "log/slog"); fn {
			case "New":
				if len(n.Args) != 1 || pkgCall(n.Args[0], "log/slog") != "DiscardHandler" {
					add(n, "logger", show(n))
				}
			case "NewJSONHandler", "NewTextHandler", "NewLogLogger":
				add(n, "logger", "slog."+fn)
			case "String", "Any":
				if len(n.Args) == 2 {
					values(n.Args)
				}
			}
			at, ok := logCall(n)
			if !ok || at >= len(n.Args) {
				break
			}
			if !isConstantText(n.Args[at]) {
				add(n, "message", show(n.Args[at]))
			}
			values(n.Args[at+1:])
		}
		return true
	})
	return out
}

// logCall answers whether c logs, and where its message is.
func logCall(c *ast.CallExpr) (int, bool) {
	var name string
	switch f := c.Fun.(type) {
	case *ast.Ident:
		name = f.Name
	case *ast.SelectorExpr:
		if name = f.Sel.Name; name == "Debug" || name == "Info" || name == "Warn" || name == "Error" || name == "Log" {
			// Common names: the receiver has to be a logger by its own name.
			if !isLoggerName(f.X) {
				return 0, false
			}
		}
	}
	at, ok := messageArg[name]
	return at, ok
}

func isLoggerName(e ast.Expr) bool {
	switch e := e.(type) {
	case *ast.Ident:
		return e.Name == "l" || strings.Contains(strings.ToLower(e.Name), "log")
	case *ast.SelectorExpr:
		return isLoggerName(e.Sel)
	case *ast.CallExpr:
		if s, ok := e.Fun.(*ast.SelectorExpr); ok && (s.Sel.Name == "With" || s.Sel.Name == "WithGroup" || s.Sel.Name == "Default") {
			return isLoggerName(s.X)
		}
		return isLoggerName(e.Fun)
	}
	return false
}

// isConstantText is false for text built in place: a call, or a "+" on anything but literals. A name is taken for a
// constant, which it is not always: the comment on the test says so.
func isConstantText(e ast.Expr) bool {
	switch e := e.(type) {
	case *ast.ParenExpr:
		return isConstantText(e.X)
	case *ast.CallExpr:
		return false
	case *ast.BinaryExpr:
		return isLiteral(e)
	}
	return true
}

func isLiteral(e ast.Expr) bool {
	switch e := e.(type) {
	case *ast.BasicLit:
		return true
	case *ast.ParenExpr:
		return isLiteral(e.X)
	case *ast.BinaryExpr:
		return isLiteral(e.X) && isLiteral(e.Y)
	}
	return false
}

func stringLit(e ast.Expr) (string, bool) {
	if l, ok := e.(*ast.BasicLit); ok && l.Kind == token.STRING {
		s, err := strconv.Unquote(l.Value)
		return s, err == nil
	}
	return "", false
}

func isFreeText(key string) bool {
	key = strings.ToLower(key)
	return slices.ContainsFunc(freeTextKeys, func(k string) bool { return key == k || strings.HasSuffix(key, "_"+k) })
}

func hasField(c *ast.CompositeLit, name string) bool {
	return slices.ContainsFunc(c.Elts, func(e ast.Expr) bool {
		kv, ok := e.(*ast.KeyValueExpr)
		if !ok {
			return false
		}
		k, ok := kv.Key.(*ast.Ident)
		return ok && k.Name == name
	})
}

// The guard on source of its own: each rule fires, and what it accepts it accepts.
func TestTheLogGuardsRules(t *testing.T) {
	const head = "package p\nimport (\"fmt\"; \"log/slog\"; \"net/http\")\nfunc f(log *slog.Logger, w http.ResponseWriter, s S, err error) {\n"
	for body, want := range map[string]string{
		`log.Info("user " + s.Name)`:                                 `message: "user " + s.Name`,
		`s.log.WarnContext(ctx, fmt.Sprintf("user %s", s.Name))`:     `message: fmt.Sprintf("user %s", s.Name)`,
		`log.With("a", 1).Error(err.Error())`:                        `message: err.Error()`,
		`d.logf(r, "x: " + err.Error())`:                             `message: "x: " + err.Error()`,
		`b.fail(w, r, "ban " + s.Name, err)`:                         `message: "ban " + s.Name`,
		`log.Info("x", "email", s.Email)`:                            `value: email=s.Email`,
		`slog.Info("x", "n", 1, "file_name", s.Name)`:                `value: file_name=s.Name`,
		`log.Info("x", slog.Int("n", 1), slog.String("url", s.URL))`: `value: url=s.URL`,
		`attrs := []any{"title", s.Title}`:                           `value: title=s.Title`,
		`attrs = append(attrs, "reason", s.Reason)`:                  `value: reason=s.Reason`,
		`_ = slog.New(slog.NewJSONHandler(w, nil))`:                  `logger: slog.New(slog.NewJSONHandler(w, nil)); logger: slog.NewJSONHandler`,
		`_ = &http.Server{Handler: nil}`:                             `logger: http.Server without ErrorLog`,
		// Accepted.
		`log.Info("a " + "b", "reason", "idle", "err", err, "user_id", s.ID, "status", 3)`: "",
		`log.Error(what, "err", err)`:                                          "",
		`http.Error(w, "x" + s.Name, 400); t.Error("x" + s.Name)`:              "",
		`_ = slog.New(slog.DiscardHandler); _ = http.Server{ErrorLog: s.Std}`:  "",
		`log.Info("x", obs.OwnAddr("relay_ip", s.IP), "zip", 1, "shape", s.S)`: "",
	} {
		var got []string
		for _, f := range guardFile(t, "p.go", []byte(head+body+"\n}")) {
			got = append(got, f.what)
		}
		if strings.Join(got, "; ") != want {
			t.Errorf("%s\n got %q\nwant %q", body, strings.Join(got, "; "), want)
		}
	}
	if got := guardFile(t, "p.go", []byte("package p\nimport \"log\"\n")); len(got) != 1 || got[0].what != `logger: import "log"` {
		t.Errorf(`import "log" = %v`, got)
	}
}
