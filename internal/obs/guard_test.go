package obs_test

import (
	"bytes"
	"fmt"
	"go/ast"
	"go/constant"
	"go/importer"
	"go/parser"
	"go/printer"
	"go/token"
	"go/types"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"
)

// The redactor makes safe what it can recognise: an id by its type or its 32 hex characters, an address and an email by
// their shape, a secret by its key. TestNoLogCallGoesPastTheRedactor holds what it cannot, over every non-test file of
// internal/ and cmd/, by reading the source:
//
//   - message: a message is a constant. One built with fmt, a "+" on anything but literals, or an error's or a value's
//     own text puts data where no key describes it.
//   - logger: a logger comes from obs.NewLogger. slog.New on any handler but the discarding one, a slog handler, the
//     log package, a library's own default logger (ownLoggers), and a value of a library's that logs by itself unless it
//     is given a logger (takesLogger) all write past the redactor.
//   - value: free text under a key that announces it (freeTextKeys) is a constant, or is allowed below with a reason. The
//     key may stand in a log call, in With or in slog.Group.
//
// A receiver is a logger when its type is slog.Logger, whatever it is called, or when its name says so. The types come
// from this module's source and the few standard packages in realImports; any other package is empty to the checker.
//
// What it does not catch:
//
//   - a message or a value that reached the call through a variable, a field or a function whose name says nothing
//   - free text under a key not in freeTextKeys, "err" and "error" above all: an error's text is cut and masked by the
//     handler, but a title or a name inside it stays
//   - a struct or a map with a secret or free text in it
//   - a message handed to a wrapper not named in messageArg, and slog.Attr values built outside a log call by hand
//   - a logger that a library outside this module returns, unless its name says it is one
//   - a library that logs by itself and is not in takesLogger or ownLoggers, a value of one that is made without a
//     literal (var s http.Server) or is an element of a list that leaves the type out, and what a library writes with
//     its package's own logger, such as certmagic's file storage
//   - http.ListenAndServe and its relatives, which make a server without an ErrorLog
//   - a write to stdout or stderr that is no log call
//
// testdata/log-guard.allow holds the exceptions, one per line with its reason, and with " x2" and so on before the reason
// when the file holds that many of the same text. A line that matches another number of calls fails too.
func TestNoLogCallGoesPastTheRedactor(t *testing.T) {
	root := filepath.Join("..", "..")
	found := map[string][]string{} // finding -> where
	mod := newModule(root)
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
			p := mod.load(filepath.ToSlash(filepath.Dir(rel)))
			if p.err != nil {
				return p.err
			}
			for _, f := range guardFile(t, mod.fset, p.files[d.Name()], p.info) {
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
		want := 1
		if m := times.FindStringSubmatch(entry); m != nil {
			entry = strings.TrimSuffix(entry, m[0])
			want, _ = strconv.Atoi(m[1])
		}
		if strings.TrimSpace(reason) == "" {
			t.Errorf("log-guard.allow:%d: no reason: %s", n+1, line)
		}
		switch at := found[entry]; {
		case len(at) == 0:
			t.Errorf("log-guard.allow:%d matches no log call any more; remove it: %s", n+1, entry)
		case len(at) != want:
			t.Errorf("log-guard.allow:%d allows %d, and there are %d: look at the new one: %s: %s", n+1, want, len(at), strings.Join(at, ", "), entry)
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

// times is the number of calls an exception allows, when it is not one.
var times = regexp.MustCompile(` x(\d+)$`)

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

// takesLogger are the library values that log by themselves unless this field is set: to stderr, or to the log package.
// An import path stands without its version. A new dependency that takes a logger belongs here.
var takesLogger = map[string]string{
	"net/http.Server":                                      "ErrorLog",
	"net/http/httputil.ReverseProxy":                       "ErrorLog",
	"github.com/caddyserver/certmagic.Config":              "Logger",
	"github.com/caddyserver/certmagic.CacheOptions":        "Logger",
	"github.com/caddyserver/certmagic.ACMEIssuer":          "Logger",
	"github.com/caddyserver/certmagic.ZeroSSLIssuer":       "Logger",
	"github.com/caddyserver/certmagic.DNSManager":          "Logger",
	"github.com/caddyserver/certmagic.CleanStorageOptions": "Logger",
	"github.com/mholt/acmez/acme.Client":                   "Logger",
	"github.com/hashicorp/go-retryablehttp.Client":         "Logger",
	"github.com/pion/turn.ServerConfig":                    "LoggerFactory",
	"github.com/pion/turn.ClientConfig":                    "LoggerFactory",
	"github.com/pion/ice.AgentConfig":                      "LoggerFactory",
	"github.com/pion/webrtc.SettingEngine":                 "LoggerFactory",
}

// ownLoggers are the library functions that make, or work with, a logger on stdout or stderr.
var ownLoggers = map[string]bool{
	"go.uber.org/zap.New": true, "go.uber.org/zap.NewProduction": true, "go.uber.org/zap.NewDevelopment": true, "go.uber.org/zap.NewExample": true,
	"github.com/pion/logging.NewDefaultLoggerFactory": true, "github.com/go-logr/stdr.New": true, "github.com/hashicorp/go-retryablehttp.NewClient": true,
	"github.com/caddyserver/certmagic.NewDefault": true, "github.com/caddyserver/certmagic.HTTPS": true, "github.com/caddyserver/certmagic.Listen": true,
	"github.com/caddyserver/certmagic.TLS": true, "github.com/caddyserver/certmagic.ManageSync": true, "github.com/caddyserver/certmagic.ManageAsync": true,
}

type finding struct {
	line int
	what string
}

func guardFile(t *testing.T, fset *token.FileSet, file *ast.File, info *types.Info) []finding {
	t.Helper()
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
		path = version.ReplaceAllString(path, "")
		local := path[strings.LastIndexByte(path, '/')+1:]
		if im.Name != nil {
			local = im.Name.Name
		}
		imported[local] = path
		if path == "log" {
			add(im, "logger", `import "log"`)
		}
	}
	pkgName := func(e ast.Expr) (path, name string) { // of <package>.<name>
		if s, ok := e.(*ast.SelectorExpr); ok {
			if x, ok := s.X.(*ast.Ident); ok && imported[x.Name] != "" {
				return imported[x.Name], s.Sel.Name
			}
		}
		return "", ""
	}
	isConst := func(e ast.Expr) bool { return isLiteral(e) || info.Types[e].Value != nil }
	values := func(args []ast.Expr) { // "key", value pairs, slog.Attr calls between them
		for i := 0; i < len(args); i++ {
			key, ok := stringOf(args[i], info)
			if !ok {
				if _, isCall := args[i].(*ast.CallExpr); isCall {
					continue // a slog.Attr, looked at on its own
				}
				i++ // a key that is not a literal
				continue
			}
			if i++; i < len(args) && isFreeText(key) && !isConst(args[i]) {
				add(args[i], "value", key+"="+show(args[i]))
			}
		}
	}
	ast.Inspect(file, func(n ast.Node) bool {
		switch n := n.(type) {
		case *ast.CompositeLit:
			path, name := pkgName(n.Type)
			if field := takesLogger[path+"."+name]; field != "" && !hasField(n, field) {
				add(n, "logger", show(n.Type)+" without "+field)
			}
			if a, ok := n.Type.(*ast.ArrayType); ok && show(a) == "[]any" {
				values(n.Elts)
			}
		case *ast.CallExpr:
			if id, ok := n.Fun.(*ast.Ident); ok && id.Name == "append" && len(n.Args) > 1 {
				values(n.Args[1:])
			}
			if id, ok := n.Fun.(*ast.Ident); ok && id.Name == "new" && len(n.Args) == 1 {
				path, name := pkgName(n.Args[0])
				if field := takesLogger[path+"."+name]; field != "" {
					add(n, "logger", show(n)+" without "+field)
				}
			}
			path, fn := pkgName(n.Fun)
			if ownLoggers[path+"."+fn] {
				add(n, "logger", show(n.Fun))
			}
			if path == "log/slog" {
				switch fn {
				case "New":
					if len(n.Args) == 1 {
						if from, h := pkgName(n.Args[0]); from == "log/slog" && h == "DiscardHandler" {
							break
						}
					}
					add(n, "logger", show(n))
				case "NewJSONHandler", "NewTextHandler", "NewLogLogger":
					add(n, "logger", "slog."+fn)
				case "String", "Any":
					if len(n.Args) == 2 {
						values(n.Args)
					}
				case "Group":
					if len(n.Args) > 1 {
						values(n.Args[1:])
					}
				}
			}
			if s, ok := n.Fun.(*ast.SelectorExpr); ok && s.Sel.Name == "With" && isLogger(s.X, info) {
				values(n.Args)
			}
			at, ok := logCall(n, info)
			if !ok || at >= len(n.Args) {
				break
			}
			if !isConstantText(n.Args[at]) && !isConst(n.Args[at]) {
				add(n, "message", show(n.Args[at]))
			}
			values(n.Args[at+1:])
		}
		return true
	})
	return out
}

// logCall answers whether c logs, and where its message is.
func logCall(c *ast.CallExpr, info *types.Info) (int, bool) {
	var name string
	switch f := c.Fun.(type) {
	case *ast.Ident:
		name = f.Name
	case *ast.SelectorExpr:
		if name = f.Sel.Name; name == "Debug" || name == "Info" || name == "Warn" || name == "Error" || name == "Log" {
			// Common names: the receiver has to be a logger.
			if !isLogger(f.X, info) {
				return 0, false
			}
		}
	}
	at, ok := messageArg[name]
	return at, ok
}

// isLogger is true for an expression whose type is slog.Logger or a pointer to one, and for one whose name says it.
func isLogger(e ast.Expr, info *types.Info) bool {
	t := info.TypeOf(e)
	if p, ok := t.(*types.Pointer); ok {
		t = p.Elem()
	}
	if n, ok := t.(*types.Named); ok && n.Obj().Pkg() != nil && n.Obj().Pkg().Path() == "log/slog" && n.Obj().Name() == "Logger" {
		return true
	}
	return isLoggerName(e)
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

// stringOf is e's text when e is a string constant, by name or written out.
func stringOf(e ast.Expr, info *types.Info) (string, bool) {
	if v := info.Types[e].Value; v != nil && v.Kind() == constant.String {
		return constant.StringVal(v), true
	}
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

// module type-checks this module's packages from their source, each once, as far as the guard needs them: errors are left
// out, so a file for another system or build tag stands beside its twin and both are read.
type module struct {
	root string
	fset *token.FileSet
	std  types.Importer
	pkgs map[string]*modulePackage // by directory
}

type modulePackage struct {
	files map[string]*ast.File // by file name
	info  *types.Info
	pkg   *types.Package
	err   error
}

const modulePath = "github.com/dilla-chat/dilla/"

// realImports are the packages outside this module that are read too: the logger itself, and what holds one.
var realImports = map[string]bool{"log/slog": true, "log": true, "context": true, "sync": true, "sync/atomic": true}

var version = regexp.MustCompile(`/v\d+\b`)

func newModule(root string) *module {
	fset := token.NewFileSet()
	return &module{root: root, fset: fset, std: importer.ForCompiler(fset, "source", nil), pkgs: map[string]*modulePackage{}}
}

func (m *module) Import(path string) (*types.Package, error) {
	if dir, ok := strings.CutPrefix(path, modulePath); ok {
		p := m.load(dir)
		return p.pkg, p.err
	}
	if realImports[path] {
		return m.std.Import(path)
	}
	bare := version.ReplaceAllString(path, "")
	empty := types.NewPackage(path, bare[strings.LastIndexByte(bare, '/')+1:])
	empty.MarkComplete()
	return empty, nil
}

func (m *module) load(dir string) *modulePackage {
	if p := m.pkgs[dir]; p != nil {
		return p
	}
	p := &modulePackage{files: map[string]*ast.File{}}
	m.pkgs[dir] = p
	entries, err := os.ReadDir(filepath.Join(m.root, dir))
	if err != nil {
		p.err = err
		return p
	}
	var files []*ast.File
	for _, e := range entries {
		if e.IsDir() || !strings.HasSuffix(e.Name(), ".go") || strings.HasSuffix(e.Name(), "_test.go") {
			continue
		}
		f, err := parser.ParseFile(m.fset, filepath.Join(m.root, dir, e.Name()), nil, parser.SkipObjectResolution)
		if err != nil {
			p.err = err
			return p
		}
		p.files[e.Name()], files = f, append(files, f)
	}
	p.pkg, p.info = check(m.fset, modulePath+dir, files, m)
	return p
}

func check(fset *token.FileSet, path string, files []*ast.File, from types.Importer) (*types.Package, *types.Info) {
	info := &types.Info{Types: map[ast.Expr]types.TypeAndValue{}, Defs: map[*ast.Ident]types.Object{}, Uses: map[*ast.Ident]types.Object{}}
	conf := types.Config{Importer: from, Error: func(error) {}, FakeImportC: true}
	pkg, _ := conf.Check(path, fset, files, info) // it answers with what it understood
	return pkg, info
}

// The guard on source of its own: each rule fires, and what it accepts it accepts.
func TestTheLogGuardsRules(t *testing.T) {
	mod := newModule(filepath.Join("..", ".."))
	const head = "package p\nimport (\"fmt\"; \"log/slog\"; \"net/http\"; \"sync/atomic\"; \"github.com/caddyserver/certmagic\"; \"github.com/pion/turn/v5\"; \"go.uber.org/zap\")\n" +
		"type D struct { diag *slog.Logger; at atomic.Pointer[slog.Logger] }\nfunc (d *D) out() *slog.Logger { return d.diag }\n" +
		"const key, fixed = \"title\", \"a word\"\nfunc f(d *D, log *slog.Logger, w http.ResponseWriter, s S, err error) {\n"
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
		// A logger by its type, whatever it is called.
		`d.diag.Info("user " + s.Name)`:           `message: "user " + s.Name`,
		`d.out().Error(err.Error())`:              `message: err.Error()`,
		`d.at.Load().Warn("x", "email", s.Email)`: `value: email=s.Email`,
		`x := d.out(); x.Warn(err.Error())`:       `message: err.Error()`,
		// Keys beside a log call.
		`_ = log.With("n", 1, "reason", s.Reason)`:            `value: reason=s.Reason`,
		`_ = d.diag.With("title", s.Title)`:                   `value: title=s.Title`,
		`_ = slog.With("title", s.Title)`:                     `value: title=s.Title`,
		`log.Info("x", slog.Group("song", "title", s.Title))`: `value: title=s.Title`,
		`log.Info("x", key, s.Title)`:                         `value: title=s.Title`,
		// Libraries that log by themselves.
		`_ = certmagic.Config{Storage: nil}`: `logger: certmagic.Config without Logger`,
		`_ = turn.ServerConfig{Realm: "x"}`:  `logger: turn.ServerConfig without LoggerFactory`,
		`_ = new(http.Server)`:               `logger: new(http.Server) without ErrorLog`,
		`_, _ = zap.NewProduction()`:         `logger: zap.NewProduction`,
		// Accepted.
		`_ = certmagic.CacheOptions{Logger: s.Certs}; log.Info(fixed, "reason", fixed); s.menu.Info("x" + s.Name)`: "",
		`log.Info("a " + "b", "reason", "idle", "err", err, "user_id", s.ID, "status", 3)`:                         "",
		`log.Error(what, "err", err)`:                                          "",
		`http.Error(w, "x" + s.Name, 400); t.Error("x" + s.Name)`:              "",
		`_ = slog.New(slog.DiscardHandler); _ = http.Server{ErrorLog: s.Std}`:  "",
		`log.Info("x", obs.OwnAddr("relay_ip", s.IP), "zip", 1, "shape", s.S)`: "",
	} {
		var got []string
		for _, f := range guardSource(t, mod, head+body+"\n}") {
			got = append(got, f.what)
		}
		if strings.Join(got, "; ") != want {
			t.Errorf("%s\n got %q\nwant %q", body, strings.Join(got, "; "), want)
		}
	}
	if got := guardSource(t, mod, "package p\nimport \"log\"\n"); len(got) != 1 || got[0].what != `logger: import "log"` {
		t.Errorf(`import "log" = %v`, got)
	}
}

func guardSource(t *testing.T, mod *module, src string) []finding {
	t.Helper()
	file, err := parser.ParseFile(mod.fset, "p.go", src, parser.SkipObjectResolution)
	if err != nil {
		t.Fatal(err)
	}
	_, info := check(mod.fset, "p", []*ast.File{file}, mod)
	return guardFile(t, mod.fset, file, info)
}
