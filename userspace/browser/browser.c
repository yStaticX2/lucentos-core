// VitreOS Browser: eigene Oberfläche mit Seitenleiste, Seiten zeichnet WebKitGTK.
// Läuft im Arch-Container (lucent-box browser). Übersetzen: siehe image/build.sh
//
// Sparsam: Ein Tab ohne Ansicht kostet nur seinen Eintrag in der Leiste. Wiederhergestellte Tabs laden
// erst beim Anklicken, unbenutzte schlafen nach einer Weile ein (ihr Web-Prozess endet).

#include <webkit/webkit.h>

typedef struct {
    char *id, *name, *color;
    WebKitNetworkSession *session; // entsteht beim ersten Gebrauch
} Jar;

typedef struct {
    WebKitWebView *view; // NULL = schläft
    WebKitWebViewSessionState *state;
    char *uri, *title;
    Jar *jar;
    gboolean pinned;
    gint64 used;
    double zoom;
    GdkTexture *shot;
    GtkWidget *row, *icon, *label, *close;
} Tab;

static GtkApplication *app;
static GtkWidget *win, *root, *box, *side, *nav, *addr, *addr_label, *pins, *scroll, *list, *foot, *stage, *empty;
static GtkWidget *reveal, *edge, *omni, *entry, *find, *find_entry, *toast, *peek, *b_back, *b_fwd, *b_load;
static GPtrArray *tabs, *jars, *closed;
static Tab *cur;
static Jar *omni_jar;
static gboolean omni_new, page_full;
static guint toast_id, peek_id, save_id, hide_id;
static GKeyFile *conf;
static char *conf_path, *data_dir;
static GtkCssProvider *css, *user_css;
static WebKitWebContext *context;
static WebKitUserContentFilter *blocker;

static void select_tab(Tab *t);
static Tab *open_tab(const char *uri, Jar *jar, gboolean show);
static void layout(void);

// ------------------------------------------------------------------ Einstellungen

static const char *DEFAULTS[][2] = {
    {"position", "links"}, {"ansicht", "voll"}, {"breite", "250"}, {"dichte", "normal"}, {"vorschau", "1"},
    {"schlaf", "10"}, {"suche", "https://duckduckgo.com/?q=%s"}, {"farben", "system"}, {"akzent", ""}, {"blocker", "1"},
};

static char *opt(const char *key) { // gehört dem Aufrufer
    char *v = g_key_file_get_string(conf, "browser", key, NULL);
    for (guint i = 0; !v && i < G_N_ELEMENTS(DEFAULTS); i++)
        if (g_str_equal(DEFAULTS[i][0], key)) v = g_strdup(DEFAULTS[i][1]);
    return v ? v : g_strdup("");
}

static gboolean is(const char *key, const char *value) {
    g_autofree char *v = opt(key);
    return g_str_equal(v, value);
}

static int num(const char *key) {
    g_autofree char *v = opt(key);
    return atoi(v);
}

static void write_conf(void) {
    g_autoptr(GError) e = NULL;
    if (!g_key_file_save_to_file(conf, conf_path, &e)) g_warning("Einstellungen nicht gespeichert: %s", e->message);
}

static void set_opt(const char *key, const char *value) {
    g_key_file_set_string(conf, "browser", key, value);
    write_conf();
    layout();
}

// ------------------------------------------------------------------ Meldung am unteren Rand

static gboolean toast_off(gpointer p) {
    gtk_widget_set_visible(toast, FALSE);
    toast_id = 0;
    return G_SOURCE_REMOVE;
}

static void say(const char *text) {
    gtk_label_set_text(GTK_LABEL(toast), text);
    gtk_widget_set_visible(toast, TRUE);
    if (toast_id) g_source_remove(toast_id);
    toast_id = g_timeout_add_seconds(4, toast_off, NULL);
}

// ------------------------------------------------------------------ Container

static gboolean is_private(Jar *j) { return g_str_equal(j->id, "privat"); }

static Jar *jar_by_id(const char *id) {
    for (guint i = 0; id && i < jars->len; i++) {
        Jar *j = jars->pdata[i];
        if (g_str_equal(j->id, id)) return j;
    }
    return jars->pdata[0];
}

static Jar *add_jar(const char *id, const char *name, const char *color) {
    Jar *j = g_new0(Jar, 1);
    j->id = g_strdup(id), j->name = g_strdup(name), j->color = g_strdup(color);
    g_ptr_array_add(jars, j);
    return j;
}

static void save_jars(void) {
    g_key_file_remove_group(conf, "container", NULL);
    for (guint i = 2; i < jars->len; i++) { // 0 und 1 sind eingebaut
        Jar *j = jars->pdata[i];
        const char *v[] = {j->name, j->color};
        g_key_file_set_string_list(conf, "container", j->id, v, 2);
    }
    write_conf();
}

static gboolean pick_path(WebKitDownload *d, const char *name, gpointer p) {
    const char *dir = g_get_user_special_dir(G_USER_DIRECTORY_DOWNLOAD);
    g_autofree char *home = g_build_filename(g_get_home_dir(), "Downloads", NULL);
    if (!dir || g_str_equal(dir, g_get_home_dir())) dir = home;
    g_mkdir_with_parents(dir, 0755);
    g_autofree char *base = g_path_get_basename(name && *name ? name : "download");
    if (base[0] == '.') base[0] = '_'; // keine versteckten Dateien von Webseiten
    char *path = g_build_filename(dir, base, NULL);
    for (int i = 1; g_file_test(path, G_FILE_TEST_EXISTS); i++) {
        g_free(path);
        const char *dot = strrchr(base, '.');
        int stem = dot && dot != base ? (int)(dot - base) : (int)strlen(base);
        g_autofree char *other = g_strdup_printf("%.*s (%d)%s", stem, base, i, base + stem);
        path = g_build_filename(dir, other, NULL);
    }
    webkit_download_set_destination(d, path);
    g_free(path);
    return TRUE;
}

static void download_done(WebKitDownload *d, gpointer p) {
    if (g_object_get_data(G_OBJECT(d), "kaputt") || !webkit_download_get_destination(d)) return;
    g_autofree char *base = g_path_get_basename(webkit_download_get_destination(d));
    g_autofree char *t = g_strdup_printf("%s ist in Downloads", base);
    say(t);
}

static void download_failed(WebKitDownload *d, GError *e, gpointer p) {
    g_object_set_data(G_OBJECT(d), "kaputt", "1");
    g_autofree char *t = g_strdup_printf("Download abgebrochen: %s", e->message);
    say(t);
}

static void download(WebKitNetworkSession *s, WebKitDownload *d, gpointer p) {
    g_signal_connect(d, "decide-destination", G_CALLBACK(pick_path), NULL);
    g_signal_connect(d, "finished", G_CALLBACK(download_done), NULL);
    g_signal_connect(d, "failed", G_CALLBACK(download_failed), NULL);
    say("Download läuft …");
}

static WebKitNetworkSession *session_of(Jar *j) {
    if (!j->session) {
        g_autofree char *d = g_build_filename(data_dir, "container", j->id, NULL);
        g_autofree char *c = g_build_filename(g_get_user_cache_dir(), "lucent-browser", j->id, NULL);
        j->session = is_private(j) ? webkit_network_session_new_ephemeral() : webkit_network_session_new(d, c);
        webkit_network_session_set_itp_enabled(j->session, TRUE);
        WebKitWebsiteDataManager *m = webkit_network_session_get_website_data_manager(j->session);
        webkit_website_data_manager_set_favicons_enabled(m, TRUE);
        if (!is_private(j)) {
            g_autofree char *k = g_build_filename(d, "cookies.sqlite", NULL);
            webkit_cookie_manager_set_persistent_storage(webkit_network_session_get_cookie_manager(j->session), k, WEBKIT_COOKIE_PERSISTENT_STORAGE_SQLITE);
        }
        g_signal_connect(j->session, "download-started", G_CALLBACK(download), NULL);
    }
    return j->session;
}

// ------------------------------------------------------------------ Tabs sichern

static gboolean save_now(gpointer p) {
    save_id = 0;
    g_autoptr(GKeyFile) k = g_key_file_new();
    int n = 0;
    for (guint i = 0; i < tabs->len; i++) {
        Tab *t = tabs->pdata[i];
        if (is_private(t->jar)) continue;
        g_autofree char *g = g_strdup_printf("%04d", n++);
        g_key_file_set_string(k, g, "uri", t->uri);
        g_key_file_set_string(k, g, "titel", t->title);
        g_key_file_set_string(k, g, "container", t->jar->id);
        g_key_file_set_boolean(k, g, "angepinnt", t->pinned);
        g_key_file_set_boolean(k, g, "offen", t == cur);
    }
    g_autofree char *path = g_build_filename(data_dir, "tabs", NULL);
    g_autoptr(GError) e = NULL;
    if (!g_key_file_save_to_file(k, path, &e)) g_warning("Tabs nicht gespeichert: %s", e->message);
    return G_SOURCE_REMOVE;
}

static void save_soon(void) {
    if (!save_id) save_id = g_timeout_add_seconds(1, save_now, NULL);
}

// ------------------------------------------------------------------ Kleine Menüs

static void popover_gone(GtkWidget *p, gpointer d) {
    g_object_ref(p);
    gtk_widget_unparent(p);
    g_idle_add_once((GSourceOnceFunc)g_object_unref, p);
}

static GtkWidget *popover(GtkWidget *parent, GtkWidget *child) {
    GtkWidget *p = gtk_popover_new();
    gtk_widget_set_parent(p, parent);
    gtk_popover_set_child(GTK_POPOVER(p), child);
    g_signal_connect(p, "closed", G_CALLBACK(popover_gone), NULL);
    return p;
}

static GtkWidget *menu_new(void) { return gtk_box_new(GTK_ORIENTATION_VERTICAL, 2); }

// Eintrag: schließt das Menü und ruft dann `f(data)`
static void item(GtkWidget *menu, const char *text, const char *color, GCallback f, gpointer data) {
    GtkWidget *b = gtk_button_new(), *l = gtk_label_new(NULL);
    g_autofree char *safe = g_markup_escape_text(text, -1);
    g_autofree char *m = color ? g_strdup_printf("<span foreground='%s'>●</span>  %s", color, safe) : g_strdup(safe);
    gtk_label_set_markup(GTK_LABEL(l), m);
    gtk_label_set_xalign(GTK_LABEL(l), 0);
    gtk_button_set_child(GTK_BUTTON(b), l);
    gtk_widget_add_css_class(b, "flat");
    g_signal_connect_swapped(b, "clicked", f, data);
    gtk_box_append(GTK_BOX(menu), b);
}

static void menu_close(GtkWidget *any) {
    GtkWidget *p = gtk_widget_get_ancestor(any, GTK_TYPE_POPOVER);
    if (p) gtk_popover_popdown(GTK_POPOVER(p));
}

static void menu_show(GtkWidget *parent, GtkWidget *menu) {
    for (GtkWidget *b = gtk_widget_get_first_child(menu); b; b = gtk_widget_get_next_sibling(b))
        if (GTK_IS_BUTTON(b)) g_signal_connect_after(b, "clicked", G_CALLBACK(menu_close), NULL);
    gtk_popover_popup(GTK_POPOVER(popover(parent, menu)));
}

// ------------------------------------------------------------------ Adressfeld in der Mitte

static void omni_show(gboolean new_tab, Jar *jar) {
    omni_new = new_tab || !cur;
    omni_jar = jar ? jar : cur ? cur->jar : jars->pdata[0];
    gtk_editable_set_text(GTK_EDITABLE(entry), omni_new ? "" : cur->uri);
    g_autofree char *hint = g_strdup_printf(omni_jar == jars->pdata[0] ? "Suchen oder Adresse eingeben" : "Suchen oder Adresse eingeben · %s", omni_jar->name);
    gtk_entry_set_placeholder_text(GTK_ENTRY(entry), hint);
    gtk_widget_set_visible(omni, TRUE);
    gtk_widget_grab_focus(entry);
}

static void omni_hide(void) {
    gtk_widget_set_visible(omni, FALSE);
    if (cur && cur->view) gtk_widget_grab_focus(GTK_WIDGET(cur->view));
}

// Adresse oder Suche? „javascript:“ und Ähnliches wird nie ausgeführt, sondern gesucht
static char *to_uri(const char *text) {
    g_autofree char *t = g_strstrip(g_strdup(text));
    static const char *ok[] = {"http://", "https://", "file://", "about:"};
    for (guint i = 0; i < G_N_ELEMENTS(ok); i++)
        if (g_str_has_prefix(t, ok[i])) return g_strdup(t);
    gboolean local = g_str_has_prefix(t, "localhost") || g_str_has_prefix(t, "127.0.0.1");
    gsize host = strcspn(t, "/?#");
    g_autofree char *h = g_strndup(t, host);
    const char *dot = strrchr(h, '.');
    if (!strpbrk(t, " \t") && !strchr(h, '@') && (local || (dot && dot != h && dot[1]))) return g_strconcat(local ? "http://" : "https://", t, NULL);
    g_autofree char *q = g_uri_escape_string(t, NULL, FALSE);
    g_autofree char *s = opt("suche");
    char **p = g_strsplit(s, "%s", 2);
    char *r = g_strconcat(p[0], q, p[0] && p[1] ? p[1] : "", NULL);
    g_strfreev(p);
    return r;
}

static void omni_go(GtkEntry *e, gpointer p) {
    const char *text = gtk_editable_get_text(GTK_EDITABLE(entry));
    if (!*text) return omni_hide();
    g_autofree char *uri = to_uri(text);
    if (omni_new) open_tab(uri, omni_jar, TRUE);
    else if (cur->view) webkit_web_view_load_uri(cur->view, uri);
    omni_hide();
}

// ------------------------------------------------------------------ Tabs: Anzeige

static void show_state(void) {
    gboolean live = cur && cur->view;
    gtk_widget_set_sensitive(b_back, live && webkit_web_view_can_go_back(cur->view));
    gtk_widget_set_sensitive(b_fwd, live && webkit_web_view_can_go_forward(cur->view));
    gtk_widget_set_sensitive(b_load, live);
    gtk_button_set_icon_name(GTK_BUTTON(b_load), live && webkit_web_view_is_loading(cur->view) ? "process-stop-symbolic" : "view-refresh-symbolic");
    g_autoptr(GUri) u = cur ? g_uri_parse(cur->uri, G_URI_FLAGS_PARSE_RELAXED, NULL) : NULL;
    const char *host = u ? g_uri_get_host(u) : NULL;
    gboolean plain = u && g_str_equal(g_uri_get_scheme(u), "http");
    g_autofree char *t = g_strconcat(plain ? "Unsicher · " : "", host && *host ? (g_str_has_prefix(host, "www.") ? host + 4 : host) : cur ? cur->uri : "Suchen oder Adresse", NULL);
    gtk_label_set_text(GTK_LABEL(addr_label), t);
    gtk_window_set_title(GTK_WINDOW(win), cur ? cur->title : "Browser");
    gtk_widget_set_visible(empty, !cur);
}

static void show_tab(Tab *t) {
    gtk_label_set_text(GTK_LABEL(t->label), t->title);
    gtk_widget_set_tooltip_text(t->row, is("vorschau", "1") ? NULL : t->title);
    gtk_accessible_update_property(GTK_ACCESSIBLE(t->row), GTK_ACCESSIBLE_PROPERTY_LABEL, t->title, -1);
    (t == cur ? gtk_widget_add_css_class : gtk_widget_remove_css_class)(t->row, "an");
    (t->view ? gtk_widget_remove_css_class : gtk_widget_add_css_class)(t->row, "schlaeft");
    gboolean full = !t->pinned && !is("ansicht", "kompakt");
    gtk_widget_set_visible(t->label, full);
    gtk_widget_set_visible(t->close, full);
}

static void set_icon(Tab *t, GdkTexture *x) {
    if (x) gtk_image_set_from_paintable(GTK_IMAGE(t->icon), GDK_PAINTABLE(x));
    else gtk_image_set_from_icon_name(GTK_IMAGE(t->icon), "web-browser-symbolic");
}

// Angepinnte nebeneinander: oben und unten in einer Reihe, seitlich zu viert, kompakt untereinander
static void fit_pins(void) {
    int n = 0;
    for (guint i = 0; i < tabs->len; i++) n += ((Tab *)tabs->pdata[i])->pinned;
    gboolean flat = is("position", "oben") || is("position", "unten");
    int per = flat ? MAX(n, 1) : is("ansicht", "kompakt") ? 1 : 4;
    gtk_flow_box_set_min_children_per_line(GTK_FLOW_BOX(pins), 1);
    gtk_flow_box_set_max_children_per_line(GTK_FLOW_BOX(pins), per);
    gtk_flow_box_set_min_children_per_line(GTK_FLOW_BOX(pins), per);
    gtk_widget_set_visible(pins, n > 0);
}

static void place_row(Tab *t) { // an die Stelle, die `tabs` vorgibt
    g_object_ref(t->row);
    GtkWidget *par = gtk_widget_get_parent(t->row);
    if (par && GTK_IS_FLOW_BOX_CHILD(par)) {
        gtk_flow_box_child_set_child(GTK_FLOW_BOX_CHILD(par), NULL);
        gtk_flow_box_remove(GTK_FLOW_BOX(pins), par);
    } else if (par) gtk_box_remove(GTK_BOX(list), t->row);
    int at = 0;
    GtkWidget *before = NULL;
    for (guint i = 0; i < tabs->len && tabs->pdata[i] != t; i++) {
        Tab *o = tabs->pdata[i];
        if (o->pinned == t->pinned) at++, before = o->row;
    }
    if (t->pinned) {
        gtk_flow_box_insert(GTK_FLOW_BOX(pins), t->row, at);
        gtk_widget_set_focusable(gtk_widget_get_parent(t->row), FALSE);
    } else gtk_box_insert_child_after(GTK_BOX(list), t->row, before);
    g_object_unref(t->row);
    fit_pins();
}

// ------------------------------------------------------------------ Vorschau beim Überfahren

static void shot_ready(GObject *o, GAsyncResult *r, gpointer p) {
    g_autoptr(GdkTexture) x = webkit_web_view_get_snapshot_finish(WEBKIT_WEB_VIEW(o), r, NULL);
    Tab *t = g_object_get_data(o, "tab");
    if (!x || !t) return;
    // Verkleinert aufheben: Ein Bild in voller Größe wären mehrere MB je Tab
    int w = gdk_texture_get_width(x), h = gdk_texture_get_height(x), tw = 320, th = MAX(1, MIN(h * 320 / MAX(w, 1), 220));
    GtkSnapshot *s = gtk_snapshot_new();
    gtk_snapshot_push_clip(s, &GRAPHENE_RECT_INIT(0, 0, tw, th));
    gtk_snapshot_append_texture(s, x, &GRAPHENE_RECT_INIT(0, 0, tw, h * 320.f / MAX(w, 1)));
    gtk_snapshot_pop(s);
    g_autoptr(GskRenderNode) node = gtk_snapshot_free_to_node(s);
    GskRenderer *re = gtk_native_get_renderer(GTK_NATIVE(win));
    if (!node || !re) return;
    g_clear_object(&t->shot);
    t->shot = gsk_renderer_render_texture(re, node, &GRAPHENE_RECT_INIT(0, 0, tw, th));
    GtkWidget *pic = g_object_get_data(G_OBJECT(peek), "bild");
    if (g_object_get_data(G_OBJECT(peek), "tab") == t) {
        gtk_picture_set_paintable(GTK_PICTURE(pic), GDK_PAINTABLE(t->shot));
        gtk_widget_set_visible(pic, TRUE);
    }
}

static void take_shot(Tab *t) {
    if (t->view && is("vorschau", "1"))
        webkit_web_view_get_snapshot(t->view, WEBKIT_SNAPSHOT_REGION_VISIBLE, WEBKIT_SNAPSHOT_OPTIONS_NONE, NULL, shot_ready, NULL);
}

static void peek_hide(void) {
    if (peek_id) g_source_remove(peek_id);
    peek_id = 0;
    g_object_set_data(G_OBJECT(peek), "tab", NULL);
    gtk_widget_set_visible(peek, FALSE);
}

static gboolean peek_show(gpointer p) {
    Tab *t = p;
    peek_id = 0;
    graphene_rect_t r;
    if (!gtk_widget_compute_bounds(t->row, root, &r)) return G_SOURCE_REMOVE;
    g_object_set_data(G_OBJECT(peek), "tab", t);
    GtkWidget *pic = g_object_get_data(G_OBJECT(peek), "bild");
    gtk_picture_set_paintable(GTK_PICTURE(pic), GDK_PAINTABLE(t->shot));
    gtk_widget_set_visible(pic, t->shot != NULL);
    gtk_label_set_text(GTK_LABEL(g_object_get_data(G_OBJECT(peek), "titel")), t->title);
    g_autofree char *sub = g_strconcat(t->jar->name, t->view ? "" : " · schläft", NULL);
    gtk_label_set_text(GTK_LABEL(g_object_get_data(G_OBJECT(peek), "unten")), sub);
    gboolean right = is("position", "rechts"), top = is("position", "oben"), bottom = is("position", "unten");
    int H = gtk_widget_get_height(root), W = gtk_widget_get_width(root);
    gtk_widget_set_halign(peek, right ? GTK_ALIGN_END : GTK_ALIGN_START);
    gtk_widget_set_valign(peek, bottom ? GTK_ALIGN_END : GTK_ALIGN_START);
    gtk_widget_set_margin_start(peek, right ? 0 : top || bottom ? CLAMP((int)r.origin.x, 8, MAX(8, W - 350)) : (int)(r.origin.x + r.size.width) + 14);
    gtk_widget_set_margin_end(peek, right ? W - (int)r.origin.x + 14 : 0);
    gtk_widget_set_margin_top(peek, bottom ? 0 : top ? (int)(r.origin.y + r.size.height) + 14 : CLAMP((int)r.origin.y, 8, MAX(8, H - 300)));
    gtk_widget_set_margin_bottom(peek, bottom ? H - (int)r.origin.y + 14 : 0);
    gtk_widget_set_visible(peek, TRUE);
    take_shot(t);
    return G_SOURCE_REMOVE;
}

static void row_enter(GtkEventController *c, double x, double y, gpointer p) {
    peek_hide();
    if (is("vorschau", "1") && p != cur) peek_id = g_timeout_add(350, peek_show, p);
}

// ------------------------------------------------------------------ Tabs: Ansicht

static void on_title(WebKitWebView *v, GParamSpec *s, Tab *t) {
    const char *n = webkit_web_view_get_title(v);
    g_free(t->title);
    t->title = g_strdup(n && *n ? n : t->uri);
    show_tab(t);
    if (t == cur) show_state();
    save_soon();
}

static void on_uri(WebKitWebView *v, GParamSpec *s, Tab *t) {
    const char *u = webkit_web_view_get_uri(v);
    if (!u || !*u) return;
    g_free(t->uri);
    t->uri = g_strdup(u);
    if (t == cur) show_state();
    save_soon();
}

static void on_icon(WebKitWebView *v, GParamSpec *s, Tab *t) { set_icon(t, webkit_web_view_get_favicon(v)); }

static void on_load(WebKitWebView *v, WebKitLoadEvent e, Tab *t) {
    if (t == cur) show_state();
}

static WebKitWebView *on_create(WebKitWebView *v, WebKitNavigationAction *a, Tab *t);
static GtkWidget *make_view(Tab *t, WebKitWebView *related);

static gboolean on_policy(WebKitWebView *v, WebKitPolicyDecision *d, WebKitPolicyDecisionType type, Tab *t) {
    if (type == WEBKIT_POLICY_DECISION_TYPE_RESPONSE) {
        WebKitResponsePolicyDecision *r = WEBKIT_RESPONSE_POLICY_DECISION(d);
        if (webkit_response_policy_decision_is_mime_type_supported(r)) return FALSE;
        webkit_policy_decision_download(d);
        return TRUE;
    }
    if (type != WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION) return FALSE;
    WebKitNavigationAction *a = webkit_navigation_policy_decision_get_navigation_action(WEBKIT_NAVIGATION_POLICY_DECISION(d));
    gboolean link = webkit_navigation_action_get_navigation_type(a) == WEBKIT_NAVIGATION_TYPE_LINK_CLICKED;
    gboolean aside = webkit_navigation_action_get_mouse_button(a) == 2 || (webkit_navigation_action_get_modifiers(a) & GDK_CONTROL_MASK);
    if (!link || !aside) return FALSE;
    open_tab(webkit_uri_request_get_uri(webkit_navigation_action_get_request(a)), t->jar, FALSE);
    webkit_policy_decision_ignore(d);
    return TRUE;
}

static void asked(GObject *o, GAsyncResult *r, gpointer p) {
    WebKitPermissionRequest *q = p;
    if (gtk_alert_dialog_choose_finish(GTK_ALERT_DIALOG(o), r, NULL) == 1) webkit_permission_request_allow(q);
    else webkit_permission_request_deny(q);
    g_object_unref(q);
}

static gboolean on_permission(WebKitWebView *v, WebKitPermissionRequest *q, Tab *t) {
    const char *what = NULL;
    if (WEBKIT_IS_GEOLOCATION_PERMISSION_REQUEST(q)) what = "deinen Standort sehen";
    else if (WEBKIT_IS_NOTIFICATION_PERMISSION_REQUEST(q)) what = "Mitteilungen schicken";
    else if (WEBKIT_IS_POINTER_LOCK_PERMISSION_REQUEST(q)) what = "den Mauszeiger festhalten";
    else if (WEBKIT_IS_CLIPBOARD_PERMISSION_REQUEST(q)) what = "deine Zwischenablage lesen";
    else if (WEBKIT_IS_USER_MEDIA_PERMISSION_REQUEST(q)) {
        WebKitUserMediaPermissionRequest *m = WEBKIT_USER_MEDIA_PERMISSION_REQUEST(q);
        what = webkit_user_media_permission_is_for_display_device(m) ? "deinen Bildschirm sehen"
             : webkit_user_media_permission_is_for_video_device(m) ? "deine Kamera benutzen" : "dein Mikrofon benutzen";
    }
    if (!what) return FALSE; // Alles andere lehnt WebKit ab
    g_autoptr(GUri) u = g_uri_parse(t->uri, G_URI_FLAGS_PARSE_RELAXED, NULL);
    GtkAlertDialog *d = gtk_alert_dialog_new("%s möchte %s", u && g_uri_get_host(u) ? g_uri_get_host(u) : "Diese Seite", what);
    const char *b[] = {"Ablehnen", "Erlauben", NULL};
    gtk_alert_dialog_set_buttons(d, b);
    gtk_alert_dialog_set_cancel_button(d, 0);
    gtk_alert_dialog_set_default_button(d, 0);
    gtk_alert_dialog_choose(d, GTK_WINDOW(win), NULL, asked, g_object_ref(q));
    g_object_unref(d);
    return TRUE;
}

static gboolean on_full(WebKitWebView *v, gpointer on) {
    page_full = on != NULL;
    layout();
    return FALSE;
}

static void close_tab(Tab *t);

static void on_close(WebKitWebView *v, Tab *t) { close_tab(t); }

static void drop_view(Tab *t) {
    if (!t->view) return;
    GtkWidget *v = GTK_WIDGET(t->view);
    g_signal_handlers_disconnect_by_data(v, t);
    g_object_set_data(G_OBJECT(v), "tab", NULL);
    t->view = NULL;
    gtk_stack_remove(GTK_STACK(stage), v);
}

static void sleep_tab(Tab *t) {
    if (!t->view || t == cur) return;
    g_clear_pointer(&t->state, webkit_web_view_session_state_unref);
    t->state = webkit_web_view_get_session_state(t->view);
    t->zoom = webkit_web_view_get_zoom_level(t->view);
    drop_view(t);
    show_tab(t);
}

static void on_crash(WebKitWebView *v, WebKitWebProcessTerminationReason r, Tab *t) {
    if (r != WEBKIT_WEB_PROCESS_TERMINATED_BY_API) say("Die Seite ist abgestürzt. Mit Strg+R lädt sie neu");
}

static GtkWidget *make_view(Tab *t, WebKitWebView *related) {
    WebKitUserContentManager *m = webkit_user_content_manager_new();
    if (blocker && is("blocker", "1")) webkit_user_content_manager_add_filter(m, blocker);
    WebKitSettings *s = webkit_settings_new();
    webkit_settings_set_enable_page_cache(s, FALSE); // hält sonst verlassene Seiten im Speicher
    webkit_settings_set_enable_developer_extras(s, TRUE);
    webkit_settings_set_enable_media_stream(s, TRUE);
    webkit_settings_set_enable_back_forward_navigation_gestures(s, TRUE);
    webkit_settings_set_enable_smooth_scrolling(s, TRUE);
    t->view = related ? g_object_new(WEBKIT_TYPE_WEB_VIEW, "related-view", related, "settings", s, "user-content-manager", m, NULL)
                      : g_object_new(WEBKIT_TYPE_WEB_VIEW, "web-context", context, "network-session", session_of(t->jar), "settings", s, "user-content-manager", m, NULL);
    g_object_unref(s);
    g_object_unref(m);
    g_object_set_data(G_OBJECT(t->view), "tab", t);
    g_signal_connect(t->view, "notify::title", G_CALLBACK(on_title), t);
    g_signal_connect(t->view, "notify::uri", G_CALLBACK(on_uri), t);
    g_signal_connect(t->view, "notify::favicon", G_CALLBACK(on_icon), t);
    g_signal_connect(t->view, "load-changed", G_CALLBACK(on_load), t);
    g_signal_connect(t->view, "create", G_CALLBACK(on_create), t);
    g_signal_connect(t->view, "close", G_CALLBACK(on_close), t);
    g_signal_connect(t->view, "decide-policy", G_CALLBACK(on_policy), t);
    g_signal_connect(t->view, "permission-request", G_CALLBACK(on_permission), t);
    g_signal_connect(t->view, "web-process-terminated", G_CALLBACK(on_crash), t);
    g_signal_connect(t->view, "enter-fullscreen", G_CALLBACK(on_full), GINT_TO_POINTER(1));
    g_signal_connect(t->view, "leave-fullscreen", G_CALLBACK(on_full), NULL);
    webkit_web_view_set_zoom_level(t->view, t->zoom);
    gtk_stack_add_child(GTK_STACK(stage), GTK_WIDGET(t->view));
    return GTK_WIDGET(t->view);
}

static void wake(Tab *t) {
    if (t->view) return;
    make_view(t, NULL);
    WebKitBackForwardListItem *at = NULL;
    if (t->state) {
        webkit_web_view_restore_session_state(t->view, t->state);
        g_clear_pointer(&t->state, webkit_web_view_session_state_unref);
        at = webkit_back_forward_list_get_current_item(webkit_web_view_get_back_forward_list(t->view));
    }
    if (at) webkit_web_view_go_to_back_forward_list_item(t->view, at);
    else webkit_web_view_load_uri(t->view, t->uri);
}

static void select_tab(Tab *t) {
    Tab *old = cur;
    peek_hide();
    if (old && old != t) old->used = g_get_monotonic_time(), take_shot(old);
    cur = t;
    if (t) {
        wake(t);
        gtk_stack_set_visible_child(GTK_STACK(stage), GTK_WIDGET(t->view));
        gtk_widget_grab_focus(GTK_WIDGET(t->view));
        show_tab(t);
    } else gtk_stack_set_visible_child(GTK_STACK(stage), empty);
    if (old && old != t) show_tab(old);
    show_state();
    save_soon();
}

static gboolean nap(gpointer p) { // jede Minute: lange unbenutzte Tabs schlafen legen
    gint64 max = num("schlaf") * 60 * G_USEC_PER_SEC, now = g_get_monotonic_time();
    for (guint i = 0; max > 0 && i < tabs->len; i++) {
        Tab *t = tabs->pdata[i];
        if (t == cur || !t->view || now - t->used < max) continue;
        // Was spielt, aufnimmt oder lädt, bleibt wach. shortcut: halb ausgefüllte Formulare gehen beim
        // Einschlafen verloren, WebKit verrät sie nicht; wenn das stört, per Skript nachsehen
        if (webkit_web_view_is_playing_audio(t->view) || webkit_web_view_is_loading(t->view)) continue;
        if (webkit_web_view_get_microphone_capture_state(t->view) != WEBKIT_MEDIA_CAPTURE_STATE_NONE) continue;
        if (webkit_web_view_get_camera_capture_state(t->view) != WEBKIT_MEDIA_CAPTURE_STATE_NONE) continue;
        sleep_tab(t);
    }
    return G_SOURCE_CONTINUE;
}

// ------------------------------------------------------------------ Tabs: anlegen, schließen, ordnen

static void free_tab(Tab *t) {
    g_clear_pointer(&t->state, webkit_web_view_session_state_unref);
    g_clear_object(&t->shot);
    g_free(t->uri), g_free(t->title), g_free(t);
}

static void close_tab(Tab *t) {
    guint i;
    if (!g_ptr_array_find(tabs, t, &i)) return;
    peek_hide();
    if (!is_private(t->jar)) g_ptr_array_add(closed, g_strdup_printf("%s %s", t->jar->id, t->uri));
    g_ptr_array_remove_index(tabs, i);
    if (t == cur) {
        cur = NULL;
        // Der Nachbar übernimmt, aber kein schlafender angepinnter Tab: der würde dafür geladen
        Tab *next = i < tabs->len ? tabs->pdata[i] : tabs->len ? tabs->pdata[tabs->len - 1] : NULL;
        select_tab(next && next->pinned && !next->view ? NULL : next);
    }
    drop_view(t);
    if (t->pinned) gtk_flow_box_remove(GTK_FLOW_BOX(pins), gtk_widget_get_parent(t->row));
    else gtk_box_remove(GTK_BOX(list), t->row);
    fit_pins();
    free_tab(t);
    save_soon();
}

static void move_tab(Tab *t, guint to) {
    g_ptr_array_remove(tabs, t);
    g_ptr_array_insert(tabs, MIN(to, tabs->len), t);
    place_row(t);
    save_soon();
}

static void pin_tab(Tab *t) {
    // Erst aus dem alten Behälter nehmen, dann den neuen wählen
    t->pinned = !t->pinned;
    guint n = 0;
    for (guint i = 0; i < tabs->len; i++) n += tabs->pdata[i] != t && ((Tab *)tabs->pdata[i])->pinned;
    move_tab(t, n);
    (t->pinned ? gtk_widget_add_css_class : gtk_widget_remove_css_class)(t->row, "pin");
    show_tab(t);
}

static void copy_tab(Tab *t) { open_tab(t->uri, t->jar, TRUE); }

static void reopen(void) {
    if (!closed->len) return;
    g_autofree char *s = g_ptr_array_steal_index(closed, closed->len - 1);
    char *sp = strchr(s, ' ');
    *sp = 0;
    open_tab(sp + 1, jar_by_id(s), TRUE);
}

static void move_to_jar(Jar *j) { // aktueller Tab noch einmal in einem anderen Container
    if (cur) open_tab(cur->uri, j, TRUE);
}

static void row_menu(GtkGestureClick *g, int n, double x, double y, Tab *t) {
    GtkWidget *m = menu_new();
    peek_hide();
    item(m, t->pinned ? "Loslösen" : "Anpinnen", NULL, G_CALLBACK(pin_tab), t);
    item(m, "Duplizieren", NULL, G_CALLBACK(copy_tab), t);
    if (t->view && t != cur) item(m, "Schlafen legen", NULL, G_CALLBACK(sleep_tab), t);
    if (t == cur)
        for (guint i = 0; i < jars->len; i++) {
            Jar *j = jars->pdata[i];
            g_autofree char *s = g_strdup_printf("In „%s“ öffnen", j->name);
            if (j != t->jar) item(m, s, j->color, G_CALLBACK(move_to_jar), j);
        }
    item(m, "Schließen", NULL, G_CALLBACK(close_tab), t);
    // An der Leiste statt an der Zeile: „Schließen“ nimmt die Zeile weg, solange das Menü noch offen ist
    GtkWidget *p = popover(side, m);
    graphene_rect_t r;
    if (gtk_widget_compute_bounds(t->row, side, &r)) gtk_popover_set_pointing_to(GTK_POPOVER(p), &(GdkRectangle){r.origin.x, r.origin.y, r.size.width, r.size.height});
    for (GtkWidget *b = gtk_widget_get_first_child(m); b; b = gtk_widget_get_next_sibling(b)) g_signal_connect_after(b, "clicked", G_CALLBACK(menu_close), NULL);
    gtk_popover_popup(GTK_POPOVER(p));
}

static void row_click(GtkGestureClick *g, int n, double x, double y, Tab *t) {
    if (gtk_gesture_single_get_current_button(GTK_GESTURE_SINGLE(g)) == 2) close_tab(t);
    else select_tab(t);
}

static gboolean row_drop(GtkDropTarget *d, const GValue *v, double x, double y, Tab *t) {
    Tab *from = g_value_get_pointer(v);
    guint to;
    if (from == t || !g_ptr_array_find(tabs, from, NULL) || from->pinned != t->pinned) return FALSE;
    g_ptr_array_find(tabs, t, &to);
    move_tab(from, to);
    return TRUE;
}

static GdkContentProvider *row_drag(GtkDragSource *s, double x, double y, Tab *t) {
    peek_hide();
    return gdk_content_provider_new_typed(G_TYPE_POINTER, t);
}

static void icon_found(GObject *o, GAsyncResult *r, gpointer row) {
    g_autoptr(GdkTexture) x = webkit_favicon_database_get_favicon_finish(WEBKIT_FAVICON_DATABASE(o), r, NULL);
    for (guint i = 0; x && i < tabs->len; i++) {
        Tab *t = tabs->pdata[i];
        if (t->row == row && !t->view) set_icon(t, x);
    }
    g_object_unref(row);
}

static Tab *add_tab(const char *uri, const char *title, Jar *jar, gboolean pinned) {
    Tab *t = g_new0(Tab, 1);
    t->uri = g_strdup(uri), t->title = g_strdup(title && *title ? title : uri), t->jar = jar, t->pinned = pinned, t->zoom = 1;
    t->used = g_get_monotonic_time();
    t->row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 10);
    gtk_widget_add_css_class(t->row, "tab");
    if (pinned) gtk_widget_add_css_class(t->row, "pin");
    if (jar != jars->pdata[0]) { // Farbe des Containers am Rand
        g_autofree char *c = g_strdup_printf("jar-%s", jar->id);
        gtk_widget_add_css_class(t->row, c);
    }
    t->icon = gtk_image_new();
    gtk_image_set_pixel_size(GTK_IMAGE(t->icon), 16);
    set_icon(t, NULL);
    t->label = gtk_label_new(NULL);
    gtk_label_set_ellipsize(GTK_LABEL(t->label), PANGO_ELLIPSIZE_END);
    gtk_label_set_xalign(GTK_LABEL(t->label), 0);
    gtk_widget_set_hexpand(t->label, TRUE);
    t->close = gtk_button_new_from_icon_name("window-close-symbolic");
    gtk_widget_add_css_class(t->close, "zu");
    gtk_widget_set_tooltip_text(t->close, "Tab schließen");
    gtk_widget_set_valign(t->close, GTK_ALIGN_CENTER);
    g_signal_connect_swapped(t->close, "clicked", G_CALLBACK(close_tab), t);
    gtk_box_append(GTK_BOX(t->row), t->icon);
    gtk_box_append(GTK_BOX(t->row), t->label);
    gtk_box_append(GTK_BOX(t->row), t->close);

    GtkGesture *click = gtk_gesture_click_new(), *right = gtk_gesture_click_new();
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(click), 0);
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(right), 3);
    g_signal_connect(right, "pressed", G_CALLBACK(row_menu), t);
    g_signal_connect(click, "released", G_CALLBACK(row_click), t);
    gtk_widget_add_controller(t->row, GTK_EVENT_CONTROLLER(click));
    gtk_widget_add_controller(t->row, GTK_EVENT_CONTROLLER(right));
    gtk_gesture_group(right, click);
    GtkEventController *over = gtk_event_controller_motion_new();
    g_signal_connect(over, "enter", G_CALLBACK(row_enter), t);
    g_signal_connect_swapped(over, "leave", G_CALLBACK(peek_hide), NULL);
    gtk_widget_add_controller(t->row, over);
    GtkDragSource *drag = gtk_drag_source_new();
    g_signal_connect(drag, "prepare", G_CALLBACK(row_drag), t);
    gtk_widget_add_controller(t->row, GTK_EVENT_CONTROLLER(drag));
    GtkDropTarget *drop = gtk_drop_target_new(G_TYPE_POINTER, GDK_ACTION_COPY);
    g_signal_connect(drop, "drop", G_CALLBACK(row_drop), t);
    gtk_widget_add_controller(t->row, GTK_EVENT_CONTROLLER(drop));

    // Neue Tabs kommen ans Ende
    g_ptr_array_add(tabs, t);
    place_row(t);
    show_tab(t);
    return t;
}

static Tab *open_tab(const char *uri, Jar *jar, gboolean show) {
    Tab *t = add_tab(uri, NULL, jar, FALSE);
    if (show) select_tab(t);
    else wake(t), show_tab(t);
    save_soon();
    return t;
}

static void popup_ready(WebKitWebView *v, Tab *t) { select_tab(t); }

static WebKitWebView *on_create(WebKitWebView *v, WebKitNavigationAction *a, Tab *from) {
    const char *u = webkit_uri_request_get_uri(webkit_navigation_action_get_request(a));
    Tab *t = add_tab(u && *u ? u : "about:blank", NULL, from->jar, FALSE);
    make_view(t, v);
    show_tab(t);
    g_signal_connect(t->view, "ready-to-show", G_CALLBACK(popup_ready), t);
    return t->view;
}

// ------------------------------------------------------------------ Container-Menü

static void new_in(Jar *j) { omni_show(TRUE, j); }

static void jar_create(GtkEntry *e, gpointer p) {
    static const char *colors[] = {"#FF9F0A", "#30D158", "#BF5AF2", "#FF453A", "#64D2FF", "#FFD60A"};
    g_autofree char *name = g_strstrip(g_strdup(gtk_editable_get_text(GTK_EDITABLE(e))));
    if (!*name) return;
    g_autofree char *id = g_strdup_printf("c%" G_GINT64_FORMAT, g_get_real_time());
    Jar *j = add_jar(id, name, colors[(jars->len - 2) % G_N_ELEMENTS(colors)]);
    save_jars();
    layout(); // Farbe ins Stylesheet
    menu_close(GTK_WIDGET(e));
    omni_show(TRUE, j);
}

static void jar_cleared(GObject *m, GAsyncResult *r, gpointer p) {
    g_autoptr(GError) e = NULL;
    say(webkit_website_data_manager_clear_finish(WEBKIT_WEBSITE_DATA_MANAGER(m), r, &e) ? "Container gelöscht" : e->message);
}

static void jar_delete(GObject *o, GAsyncResult *r, gpointer p) {
    Jar *j = p;
    if (gtk_alert_dialog_choose_finish(GTK_ALERT_DIALOG(o), r, NULL) != 1) return;
    for (guint i = tabs->len; i-- > 0;)
        if (((Tab *)tabs->pdata[i])->jar == j) close_tab(tabs->pdata[i]);
    webkit_website_data_manager_clear(webkit_network_session_get_website_data_manager(session_of(j)), WEBKIT_WEBSITE_DATA_ALL, 0, NULL, jar_cleared, NULL);
    g_ptr_array_remove(jars, j); // bleibt im Speicher, bis WebKit fertig ist
    save_jars();
}

static void jar_ask(Jar *j) {
    GtkAlertDialog *d = gtk_alert_dialog_new("Container „%s“ löschen?", j->name);
    gtk_alert_dialog_set_detail(d, "Seine Tabs werden geschlossen, Anmeldungen und Cookies darin gelöscht.");
    const char *b[] = {"Abbrechen", "Löschen", NULL};
    gtk_alert_dialog_set_buttons(d, b);
    gtk_alert_dialog_set_cancel_button(d, 0);
    gtk_alert_dialog_choose(d, GTK_WINDOW(win), NULL, jar_delete, j);
    g_object_unref(d);
}

static void jar_menu(GtkWidget *b) {
    GtkWidget *m = menu_new(), *e = gtk_entry_new();
    for (guint i = 0; i < jars->len; i++) {
        Jar *j = jars->pdata[i];
        item(m, j->name, j->color, G_CALLBACK(new_in), j);
    }
    for (guint i = 2; i < jars->len; i++) {
        Jar *j = jars->pdata[i];
        g_autofree char *s = g_strdup_printf("„%s“ löschen …", j->name);
        item(m, s, NULL, G_CALLBACK(jar_ask), j);
    }
    gtk_entry_set_placeholder_text(GTK_ENTRY(e), "Neuer Container");
    g_signal_connect(e, "activate", G_CALLBACK(jar_create), NULL);
    gtk_box_append(GTK_BOX(m), e);
    menu_show(b, m);
}

// ------------------------------------------------------------------ Einstellungen: Fenster

typedef struct { const char *key, *title, *names[6], *values[6]; } Choice;

static const Choice CHOICES[] = {
    {"position", "Position der Leiste", {"Links", "Rechts", "Oben", "Unten"}, {"links", "rechts", "oben", "unten"}},
    {"ansicht", "Ansicht", {"Voll", "Kompakt (nur Symbole)", "Ausgeblendet, erscheint am Rand"}, {"voll", "kompakt", "versteckt"}},
    {"dichte", "Höhe der Tabs", {"Normal", "Niedrig", "Hoch"}, {"normal", "niedrig", "hoch"}},
    {"farben", "Farben", {"Wie das System", "Dunkel", "Hell"}, {"system", "dark", "light"}},
    {"schlaf", "Unbenutzte Tabs schlafen nach", {"2 Minuten", "10 Minuten", "30 Minuten", "1 Stunde", "Nie"}, {"2", "10", "30", "60", "0"}},
    {"suche", "Suchmaschine", {"DuckDuckGo", "Google", "Startpage", "Ecosia", "Brave"}, {"https://duckduckgo.com/?q=%s", "https://www.google.com/search?q=%s", "https://www.startpage.com/do/search?q=%s", "https://www.ecosia.org/search?q=%s", "https://search.brave.com/search?q=%s"}},
};

static void chosen(GtkDropDown *d, GParamSpec *s, gpointer c) { set_opt(((const Choice *)c)->key, ((const Choice *)c)->values[gtk_drop_down_get_selected(d)]); }

static void switched(GtkSwitch *w, GParamSpec *s, gpointer key) { set_opt(key, gtk_switch_get_active(w) ? "1" : "0"); }

static void sized(GtkRange *r, gpointer p) {
    g_autofree char *v = g_strdup_printf("%d", (int)gtk_range_get_value(r));
    set_opt("breite", v);
}

static void colored(GtkColorDialogButton *b, GParamSpec *s, gpointer p) {
    const GdkRGBA *c = gtk_color_dialog_button_get_rgba(b);
    g_autofree char *v = g_strdup_printf("#%02X%02X%02X", (int)(c->red * 255 + .5), (int)(c->green * 255 + .5), (int)(c->blue * 255 + .5));
    set_opt("akzent", v);
}

static void line(GtkWidget *grid, int y, const char *title, GtkWidget *w) {
    GtkWidget *l = gtk_label_new(title);
    gtk_label_set_xalign(GTK_LABEL(l), 0);
    gtk_widget_set_hexpand(l, TRUE);
    gtk_widget_set_halign(w, GTK_ALIGN_END);
    gtk_widget_set_valign(w, GTK_ALIGN_CENTER);
    gtk_grid_attach(GTK_GRID(grid), l, 0, y, 1, 1);
    gtk_grid_attach(GTK_GRID(grid), w, 1, y, 1, 1);
}

static void settings(void) {
    GtkWidget *w = gtk_window_new(), *g = gtk_grid_new();
    gtk_window_set_title(GTK_WINDOW(w), "Browser-Einstellungen");
    gtk_window_set_transient_for(GTK_WINDOW(w), GTK_WINDOW(win));
    gtk_window_set_default_size(GTK_WINDOW(w), 520, -1);
    gtk_grid_set_row_spacing(GTK_GRID(g), 14);
    gtk_grid_set_column_spacing(GTK_GRID(g), 24);
    gtk_widget_add_css_class(g, "einstellungen");
    int y = 0;
    for (guint i = 0; i < G_N_ELEMENTS(CHOICES); i++) {
        const Choice *c = &CHOICES[i];
        g_autofree char *v = opt(c->key);
        GtkWidget *d = gtk_drop_down_new_from_strings((const char *const *)c->names);
        for (int n = 0; c->names[n]; n++)
            if (g_str_equal(c->values[n], v)) gtk_drop_down_set_selected(GTK_DROP_DOWN(d), n);
        g_signal_connect(d, "notify::selected", G_CALLBACK(chosen), (gpointer)c);
        line(g, y++, c->title, d);
    }
    GtkWidget *s = gtk_scale_new_with_range(GTK_ORIENTATION_HORIZONTAL, 180, 420, 10);
    gtk_range_set_value(GTK_RANGE(s), num("breite"));
    gtk_widget_set_size_request(s, 200, -1);
    g_signal_connect(s, "value-changed", G_CALLBACK(sized), NULL);
    line(g, y++, "Breite der Leiste", s);
    GtkWidget *c = gtk_color_dialog_button_new(gtk_color_dialog_new());
    GdkRGBA rgba = {0.04, 0.52, 1, 1};
    g_autofree char *a = opt("akzent");
    gdk_rgba_parse(&rgba, a);
    gtk_color_dialog_button_set_rgba(GTK_COLOR_DIALOG_BUTTON(c), &rgba);
    g_signal_connect(c, "notify::rgba", G_CALLBACK(colored), NULL);
    line(g, y++, "Eigene Akzentfarbe", c);
    const char *sw[][2] = {{"vorschau", "Vorschau beim Überfahren der Tabs"}, {"blocker", "Werbung und Tracker blockieren (neue Tabs)"}};
    for (int i = 0; i < 2; i++) {
        GtkWidget *b = gtk_switch_new();
        gtk_switch_set_active(GTK_SWITCH(b), is(sw[i][0], "1"));
        g_signal_connect(b, "notify::active", G_CALLBACK(switched), (gpointer)sw[i][0]);
        // sw liegt auf dem Stapel, die Texte darin sind fest
        line(g, y++, sw[i][1], b);
    }
    GtkWidget *hint = gtk_label_new("Noch mehr: eigenes CSS in ~/.config/lucent/browser.css");
    gtk_widget_add_css_class(hint, "leise");
    gtk_grid_attach(GTK_GRID(g), hint, 0, y, 2, 1);
    gtk_window_set_child(GTK_WINDOW(w), g);
    gtk_window_present(GTK_WINDOW(w));
}

// ------------------------------------------------------------------ Aussehen

static char *system_opt(const char *key) { // aus den Einstellungen von VitreOS
    g_autofree char *p = g_build_filename(g_get_user_config_dir(), "lucent/settings.conf", NULL), *t = NULL;
    if (!g_file_get_contents(p, &t, NULL, NULL)) return NULL;
    char **l = g_strsplit(t, "\n", -1), *r = NULL;
    for (int i = 0; l[i] && !r; i++) {
        char **kv = g_strsplit(l[i], "=", 2);
        if (kv[0] && kv[1] && g_str_equal(g_strstrip(kv[0]), key)) r = g_strdup(g_strstrip(kv[1]));
        g_strfreev(kv);
    }
    g_strfreev(l);
    return r;
}

static const char STYLE[] =
    "window{background:@bg;color:@fg;font-family:Inter,sans-serif;font-size:13px;}"
    ".side{background:@leiste;padding:8px;}"
    ".side button,.tab{border-radius:10px;border:none;background:none;box-shadow:none;color:@fg;min-height:0;transition:background 180ms cubic-bezier(.25,1,.5,1),opacity 180ms cubic-bezier(.25,1,.5,1);}"
    ".side button{padding:8px;}.side button:hover,.tab:hover{background:alpha(@fg,.08);}"
    ".side button:disabled{opacity:.3;}"
    ".side button.adresse{background:alpha(@fg,.07);padding:8px 12px;}.side button.adresse:hover{background:alpha(@fg,.12);}"
    ".tab{padding:0 8px 0 11px;}.tab.an{background:alpha(@akzent,.24);}.tab.schlaeft{opacity:.55;}"
    ".tab.pin{background:alpha(@fg,.06);padding:0 11px;}.tab.pin.an{background:alpha(@akzent,.34);}"
    ".side .tab button.zu{padding:3px;opacity:0;border-radius:6px;}.tab:hover button.zu,.tab button.zu:focus-visible{opacity:.8;}"
    "flowboxchild{padding:0;border-radius:10px;}"
    ".omni{background:@karte;border-radius:18px;padding:8px;box-shadow:0 18px 60px rgba(0,0,0,.45);border:1px solid alpha(@fg,.12);}"
    ".omni entry{background:none;border:none;box-shadow:none;outline:none;font-size:18px;min-height:44px;color:@fg;}"
    ".vorschau{background:@karte;border-radius:14px;padding:8px;box-shadow:0 10px 36px rgba(0,0,0,.4);border:1px solid alpha(@fg,.10);}"
    ".vorschau picture{border-radius:8px;}.leise{opacity:.6;}"
    ".meldung{background:@karte;border-radius:999px;padding:10px 18px;box-shadow:0 8px 28px rgba(0,0,0,.35);}"
    ".finden{background:@karte;border-radius:12px;padding:6px;}"
    ".einstellungen{padding:22px;}.leer{opacity:.45;font-size:15px;}"
    "popover contents{border-radius:14px;padding:6px;background:@karte;color:@fg;}popover button label{font-weight:normal;}"
    "switch:checked,scale highlight{background:@akzent;}";

static void style(void) {
    g_autofree char *mode = opt("farben"), *accent = opt("akzent"), *sys = system_opt("appearance.scheme"), *sys_accent = system_opt("appearance.accent");
    gboolean dark = g_str_equal(mode, "system") ? !(sys && g_str_equal(sys, "light")) : g_str_equal(mode, "dark");
    GdkRGBA probe;
    const char *a = gdk_rgba_parse(&probe, accent) ? accent : sys_accent && gdk_rgba_parse(&probe, sys_accent) ? sys_accent : "#0A84FF";
    int h = is("dichte", "niedrig") ? 28 : is("dichte", "hoch") ? 44 : 36;
    g_object_set(gtk_settings_get_default(), "gtk-application-prefer-dark-theme", dark, NULL);
    g_autoptr(GString) s = g_string_new(NULL);
    g_string_append_printf(s, "@define-color akzent %s;", a);
    g_string_append(s, dark ? "@define-color bg #18181C;@define-color leiste #1E1E24;@define-color karte #2A2A32;@define-color fg #F5F5F7;"
                            : "@define-color bg #F5F5F7;@define-color leiste #E9E9EE;@define-color karte #FFFFFF;@define-color fg #1D1D1F;");
    g_string_append(s, STYLE);
    g_string_append_printf(s, ".tab{min-height:%dpx;}", h);
    for (guint i = 1; i < jars->len; i++) {
        Jar *j = jars->pdata[i];
        g_string_append_printf(s, ".tab.jar-%s{box-shadow:inset 3px 0 %s;}", j->id, j->color);
    }
    gtk_css_provider_load_from_string(css, s->str);
}

static void compact_next(void) {
    set_opt("ansicht", is("ansicht", "voll") ? "kompakt" : is("ansicht", "kompakt") ? "versteckt" : "voll");
}

// Leiste an ihren Platz: neben der Seite oder (ausgeblendet) als Schublade darüber
static void layout(void) {
    if (!win) return;
    style();
    gboolean right = is("position", "rechts"), bottom = is("position", "unten"), flat = is("position", "oben") || bottom;
    gboolean small = is("ansicht", "kompakt"), hidden = is("ansicht", "versteckt");
    GtkOrientation along = flat ? GTK_ORIENTATION_HORIZONTAL : GTK_ORIENTATION_VERTICAL;
    GtkOrientation across = flat ? GTK_ORIENTATION_VERTICAL : GTK_ORIENTATION_HORIZONTAL;
    gtk_orientable_set_orientation(GTK_ORIENTABLE(box), across);
    gtk_orientable_set_orientation(GTK_ORIENTABLE(side), along);
    gtk_orientable_set_orientation(GTK_ORIENTABLE(list), along);
    gtk_orientable_set_orientation(GTK_ORIENTABLE(nav), small && !flat ? GTK_ORIENTATION_VERTICAL : GTK_ORIENTATION_HORIZONTAL);
    gtk_orientable_set_orientation(GTK_ORIENTABLE(foot), small && !flat ? GTK_ORIENTATION_VERTICAL : GTK_ORIENTATION_HORIZONTAL);
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), flat ? GTK_POLICY_AUTOMATIC : GTK_POLICY_NEVER, flat ? GTK_POLICY_NEVER : GTK_POLICY_AUTOMATIC);
    fit_pins();
    // Liegt die Leiste quer, gehört der Platz den Tabs
    gtk_widget_set_hexpand(nav, !flat);
    gtk_widget_set_hexpand(foot, !flat);
    gtk_widget_set_size_request(side, flat ? -1 : small ? 56 : num("breite"), -1);
    gtk_widget_set_visible(addr_label, !small);
    gtk_widget_set_size_request(addr, flat && !small ? 220 : -1, -1);
    for (guint i = 0; i < tabs->len; i++) {
        Tab *t = tabs->pdata[i];
        gtk_widget_set_size_request(t->row, flat && !small && !t->pinned ? 190 : -1, -1);
        show_tab(t);
    }

    g_object_ref(side);
    if (gtk_widget_get_parent(side) == box) gtk_box_remove(GTK_BOX(box), side);
    else if (gtk_widget_get_parent(side)) gtk_revealer_set_child(GTK_REVEALER(reveal), NULL);
    if (hidden) gtk_revealer_set_child(GTK_REVEALER(reveal), side);
    else if (right || bottom) gtk_box_append(GTK_BOX(box), side);
    else gtk_box_prepend(GTK_BOX(box), side);
    g_object_unref(side);

    GtkAlign h = flat ? GTK_ALIGN_FILL : right ? GTK_ALIGN_END : GTK_ALIGN_START, v = !flat ? GTK_ALIGN_FILL : bottom ? GTK_ALIGN_END : GTK_ALIGN_START;
    GtkWidget *both[] = {reveal, edge};
    for (int i = 0; i < 2; i++) gtk_widget_set_halign(both[i], h), gtk_widget_set_valign(both[i], v);
    gtk_widget_set_size_request(edge, flat ? -1 : 5, flat ? 5 : -1);
    gtk_revealer_set_transition_type(GTK_REVEALER(reveal), flat ? (bottom ? GTK_REVEALER_TRANSITION_TYPE_SLIDE_UP : GTK_REVEALER_TRANSITION_TYPE_SLIDE_DOWN) : right ? GTK_REVEALER_TRANSITION_TYPE_SLIDE_LEFT : GTK_REVEALER_TRANSITION_TYPE_SLIDE_RIGHT);
    gtk_widget_set_visible(edge, hidden && !page_full);
    gtk_widget_set_visible(reveal, hidden && !page_full);
    gtk_widget_set_visible(side, !page_full);
}

static void edge_in(void) {
    if (hide_id) g_source_remove(hide_id), hide_id = 0;
    gtk_revealer_set_reveal_child(GTK_REVEALER(reveal), TRUE);
}

static gboolean edge_off(gpointer p) {
    hide_id = 0;
    gtk_revealer_set_reveal_child(GTK_REVEALER(reveal), FALSE);
    return G_SOURCE_REMOVE;
}

static void edge_out(void) {
    if (!hide_id) hide_id = g_timeout_add(350, edge_off, NULL);
}

// ------------------------------------------------------------------ Tasten

static void on_find(GtkEditable *e, gpointer p) {
    if (cur && cur->view) webkit_find_controller_search(webkit_web_view_get_find_controller(cur->view), gtk_editable_get_text(e), WEBKIT_FIND_OPTIONS_CASE_INSENSITIVE | WEBKIT_FIND_OPTIONS_WRAP_AROUND, 1000);
}

static void find_next(GtkEntry *e, gpointer p) {
    if (cur && cur->view) webkit_find_controller_search_next(webkit_web_view_get_find_controller(cur->view));
}

static void find_hide(void) {
    gtk_widget_set_visible(find, FALSE);
    if (cur && cur->view) webkit_find_controller_search_finish(webkit_web_view_get_find_controller(cur->view)), gtk_widget_grab_focus(GTK_WIDGET(cur->view));
}

static void go_back(void) { if (cur && cur->view) webkit_web_view_go_back(cur->view); }
static void go_fwd(void) { if (cur && cur->view) webkit_web_view_go_forward(cur->view); }
static void go_load(void) {
    if (!cur || !cur->view) return;
    if (webkit_web_view_is_loading(cur->view)) webkit_web_view_stop_loading(cur->view);
    else webkit_web_view_reload(cur->view);
}

static void step_tab(int d) {
    guint i;
    if (cur && g_ptr_array_find(tabs, cur, &i)) select_tab(tabs->pdata[(i + tabs->len + d) % tabs->len]);
}

static void zoom(double f) {
    if (cur && cur->view) webkit_web_view_set_zoom_level(cur->view, f ? CLAMP(webkit_web_view_get_zoom_level(cur->view) * f, .3, 4) : 1);
}

static gboolean on_key(GtkEventControllerKey *c, guint key, guint code, GdkModifierType m, gpointer p) {
    gboolean ctrl = m & GDK_CONTROL_MASK, shift = m & GDK_SHIFT_MASK, alt = m & GDK_ALT_MASK;
    key = gdk_keyval_to_lower(key);
    if (key == GDK_KEY_Escape && gtk_widget_get_visible(omni)) return omni_hide(), TRUE;
    if (key == GDK_KEY_Escape && gtk_widget_get_visible(find)) return find_hide(), TRUE;
    if (key == GDK_KEY_F5) return go_load(), TRUE;
    if (key == GDK_KEY_F11) return (gtk_window_is_fullscreen(GTK_WINDOW(win)) ? gtk_window_unfullscreen : gtk_window_fullscreen)(GTK_WINDOW(win)), TRUE;
    if (alt && !ctrl && key == GDK_KEY_Left) return go_back(), TRUE;
    if (alt && !ctrl && key == GDK_KEY_Right) return go_fwd(), TRUE;
    if (!ctrl || alt) return FALSE;
    if (key >= GDK_KEY_1 && key <= GDK_KEY_9) {
        guint i = key == GDK_KEY_9 ? tabs->len - 1 : key - GDK_KEY_1;
        if (tabs->len && i < tabs->len) select_tab(tabs->pdata[i]);
        return TRUE;
    }
    switch (key) {
    case GDK_KEY_t: shift ? reopen() : omni_show(TRUE, NULL); return TRUE;
    case GDK_KEY_w: if (cur) close_tab(cur); return TRUE;
    case GDK_KEY_l: omni_show(FALSE, NULL); return TRUE;
    case GDK_KEY_r: go_load(); return TRUE;
    case GDK_KEY_b: compact_next(); return TRUE;
    case GDK_KEY_d: if (cur) pin_tab(cur); return TRUE;
    case GDK_KEY_f: gtk_widget_set_visible(find, TRUE); gtk_widget_grab_focus(find_entry); return TRUE;
    case GDK_KEY_comma: settings(); return TRUE;
    case GDK_KEY_Tab: step_tab(1); return TRUE;
    case GDK_KEY_ISO_Left_Tab: step_tab(-1); return TRUE;
    case GDK_KEY_plus: case GDK_KEY_equal: case GDK_KEY_KP_Add: zoom(1.1); return TRUE;
    case GDK_KEY_minus: case GDK_KEY_KP_Subtract: zoom(1 / 1.1); return TRUE;
    case GDK_KEY_0: case GDK_KEY_KP_0: zoom(0); return TRUE;
    }
    return FALSE;
}

// ------------------------------------------------------------------ Start

static GtkWidget *button(GtkWidget *into, const char *icon, const char *tip, GCallback f) {
    GtkWidget *b = gtk_button_new_from_icon_name(icon);
    gtk_widget_set_tooltip_text(b, tip);
    gtk_widget_set_hexpand(b, into == nav || into == foot);
    g_signal_connect_swapped(b, "clicked", f, b);
    gtk_box_append(GTK_BOX(into), b);
    return b;
}

static void addr_click(void) { omni_show(FALSE, NULL); }
static void plus_click(void) { omni_show(TRUE, NULL); }

// Häufigste Werbe- und Messdienste. Klein gehalten: Jede Regel kostet in jedem Web-Prozess Speicher
static const char *BLOCK[] = {"doubleclick.net", "googlesyndication.com", "googleadservices.com", "google-analytics.com", "googletagmanager.com", "googletagservices.com", "adservice.google.com", "amazon-adsystem.com", "adnxs.com", "criteo.com", "criteo.net", "taboola.com", "outbrain.com", "scorecardresearch.com", "quantserve.com", "hotjar.com", "rubiconproject.com", "pubmatic.com", "openx.net", "casalemedia.com", "adform.net", "smartadserver.com", "moatads.com", "bluekai.com", "krxd.net", "demdex.net", "ioam.de", "yieldlab.net", "teads.tv", "connect.facebook.net", "bat.bing.com", "clarity.ms"};

static void restore(void);

static void filter_ready(GObject *o, GAsyncResult *r, gpointer p) {
    g_autoptr(GError) e = NULL;
    blocker = webkit_user_content_filter_store_save_finish(WEBKIT_USER_CONTENT_FILTER_STORE(o), r, &e);
    if (e) g_warning("Werbeblocker: %s", e->message);
    restore();
}

static void load_filter(void) {
    g_autofree char *dir = g_build_filename(data_dir, "filter", NULL);
    g_autoptr(WebKitUserContentFilterStore) s = webkit_user_content_filter_store_new(dir);
    g_autoptr(GString) j = g_string_new("[");
    for (guint i = 0; i < G_N_ELEMENTS(BLOCK); i++) {
        char **p = g_strsplit(BLOCK[i], ".", -1);
        g_autofree char *d = g_strjoinv("\\\\.", p);
        g_strfreev(p);
        g_string_append_printf(j, "%s{\"trigger\":{\"url-filter\":\"^https?://([^/]+\\\\.)?%s/\",\"load-type\":[\"third-party\"]},\"action\":{\"type\":\"block\"}}", i ? "," : "", d);
    }
    g_string_append(j, "]");
    g_autoptr(GBytes) b = g_bytes_new(j->str, j->len);
    webkit_user_content_filter_store_save(s, "werbung", b, NULL, filter_ready, NULL);
}

static char **wanted; // Adressen aus dem Aufruf, bis der Filter bereit ist
static gboolean ready;

static void open_wanted(void) {
    for (int i = 0; wanted && wanted[i]; i++) open_tab(wanted[i], jars->pdata[0], TRUE);
    g_clear_pointer(&wanted, g_strfreev);
}

static void restore(void) {
    g_autoptr(GKeyFile) k = g_key_file_new();
    g_autofree char *path = g_build_filename(data_dir, "tabs", NULL);
    Tab *open = NULL;
    if (g_key_file_load_from_file(k, path, 0, NULL)) {
        char **g = g_key_file_get_groups(k, NULL);
        for (int i = 0; g[i]; i++) {
            g_autofree char *u = g_key_file_get_string(k, g[i], "uri", NULL), *n = g_key_file_get_string(k, g[i], "titel", NULL), *c = g_key_file_get_string(k, g[i], "container", NULL);
            if (!u) continue;
            Tab *t = add_tab(u, n, jar_by_id(c), g_key_file_get_boolean(k, g[i], "angepinnt", NULL));
            if (g_key_file_get_boolean(k, g[i], "offen", NULL)) open = t;
            WebKitFaviconDatabase *db = webkit_website_data_manager_get_favicon_database(webkit_network_session_get_website_data_manager(session_of(t->jar)));
            if (db) webkit_favicon_database_get_favicon(db, u, NULL, icon_found, g_object_ref(t->row));
        }
        g_strfreev(g);
    }
    ready = TRUE;
    layout();
    if (wanted) open_wanted();
    else select_tab(open);
    if (!cur) omni_show(TRUE, NULL);
}

static GtkWidget *over(GtkWidget *w, const char *cls, GtkAlign h, GtkAlign v) {
    gtk_widget_add_css_class(w, cls);
    gtk_widget_set_halign(w, h);
    gtk_widget_set_valign(w, v);
    gtk_widget_set_visible(w, FALSE);
    gtk_overlay_add_overlay(GTK_OVERLAY(root), w);
    return w;
}

static GtkEventController *hover(GtkWidget *w) {
    GtkEventController *c = gtk_event_controller_motion_new();
    g_signal_connect_swapped(c, "enter", G_CALLBACK(edge_in), NULL);
    g_signal_connect_swapped(c, "leave", G_CALLBACK(edge_out), NULL);
    gtk_widget_add_controller(w, c);
    return c;
}

static gboolean on_quit(GtkWindow *w, gpointer p) {
    if (ready) save_now(NULL);
    return FALSE;
}

static void build(void) {
    win = gtk_application_window_new(app);
    gtk_window_set_default_size(GTK_WINDOW(win), 1200, 780);
    g_signal_connect(win, "close-request", G_CALLBACK(on_quit), NULL);
    root = gtk_overlay_new();
    box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_overlay_set_child(GTK_OVERLAY(root), box);
    gtk_window_set_child(GTK_WINDOW(win), root);
    stage = gtk_stack_new();
    gtk_widget_set_hexpand(stage, TRUE);
    gtk_widget_set_vexpand(stage, TRUE);
    gtk_box_append(GTK_BOX(box), stage);
    empty = gtk_label_new("Strg+T öffnet einen neuen Tab");
    gtk_widget_add_css_class(empty, "leer");
    gtk_stack_add_child(GTK_STACK(stage), empty);

    side = gtk_box_new(GTK_ORIENTATION_VERTICAL, 8);
    gtk_widget_add_css_class(side, "side");
    nav = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 2);
    b_back = button(nav, "go-previous-symbolic", "Zurück (Alt+←)", G_CALLBACK(go_back));
    b_fwd = button(nav, "go-next-symbolic", "Vor (Alt+→)", G_CALLBACK(go_fwd));
    b_load = button(nav, "view-refresh-symbolic", "Neu laden (Strg+R)", G_CALLBACK(go_load));
    gtk_box_append(GTK_BOX(side), nav);
    addr = gtk_button_new();
    gtk_widget_add_css_class(addr, "adresse");
    gtk_widget_set_tooltip_text(addr, "Adresse (Strg+L)");
    GtkWidget *ab = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
    gtk_box_append(GTK_BOX(ab), gtk_image_new_from_icon_name("edit-find-symbolic"));
    addr_label = gtk_label_new(NULL);
    gtk_label_set_ellipsize(GTK_LABEL(addr_label), PANGO_ELLIPSIZE_END);
    gtk_box_append(GTK_BOX(ab), addr_label);
    gtk_button_set_child(GTK_BUTTON(addr), ab);
    g_signal_connect_swapped(addr, "clicked", G_CALLBACK(addr_click), NULL);
    gtk_box_append(GTK_BOX(side), addr);
    pins = gtk_flow_box_new();
    gtk_flow_box_set_selection_mode(GTK_FLOW_BOX(pins), GTK_SELECTION_NONE);
    gtk_flow_box_set_row_spacing(GTK_FLOW_BOX(pins), 4);
    gtk_flow_box_set_column_spacing(GTK_FLOW_BOX(pins), 4);
    gtk_widget_set_valign(pins, GTK_ALIGN_START);
    gtk_widget_set_visible(pins, FALSE);
    gtk_box_append(GTK_BOX(side), pins);
    scroll = gtk_scrolled_window_new();
    gtk_widget_set_vexpand(scroll, TRUE);
    gtk_widget_set_hexpand(scroll, TRUE);
    list = gtk_box_new(GTK_ORIENTATION_VERTICAL, 3);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), list);
    gtk_box_append(GTK_BOX(side), scroll);
    foot = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 2);
    button(foot, "list-add-symbolic", "Neuer Tab (Strg+T)", G_CALLBACK(plus_click));
    button(foot, "view-grid-symbolic", "Container", G_CALLBACK(jar_menu));
    button(foot, "view-dual-symbolic", "Voll, kompakt, ausgeblendet (Strg+B)", G_CALLBACK(compact_next));
    button(foot, "open-menu-symbolic", "Einstellungen (Strg+,)", G_CALLBACK(settings));
    gtk_box_append(GTK_BOX(side), foot);
    gtk_widget_set_hexpand(side, FALSE);
    gtk_widget_set_hexpand_set(side, TRUE);
    gtk_widget_set_vexpand_set(side, TRUE);

    edge = over(gtk_box_new(GTK_ORIENTATION_VERTICAL, 0), "rand", GTK_ALIGN_START, GTK_ALIGN_FILL);
    reveal = over(gtk_revealer_new(), "schublade", GTK_ALIGN_START, GTK_ALIGN_FILL);
    hover(edge);
    hover(reveal);

    omni = over(gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0), "omni", GTK_ALIGN_CENTER, GTK_ALIGN_START);
    gtk_widget_set_margin_top(omni, 120);
    entry = gtk_entry_new();
    gtk_widget_set_size_request(entry, 560, -1);
    g_signal_connect(entry, "activate", G_CALLBACK(omni_go), NULL);
    gtk_box_append(GTK_BOX(omni), entry);

    find = over(gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 4), "finden", GTK_ALIGN_END, GTK_ALIGN_START);
    gtk_widget_set_margin_top(find, 14);
    gtk_widget_set_margin_end(find, 22);
    find_entry = gtk_entry_new();
    gtk_entry_set_placeholder_text(GTK_ENTRY(find_entry), "Auf der Seite suchen");
    g_signal_connect(find_entry, "changed", G_CALLBACK(on_find), NULL);
    g_signal_connect(find_entry, "activate", G_CALLBACK(find_next), NULL);
    gtk_box_append(GTK_BOX(find), find_entry);

    toast = over(gtk_label_new(NULL), "meldung", GTK_ALIGN_CENTER, GTK_ALIGN_END);
    gtk_widget_set_margin_bottom(toast, 26);

    peek = over(gtk_box_new(GTK_ORIENTATION_VERTICAL, 6), "vorschau", GTK_ALIGN_START, GTK_ALIGN_START);
    gtk_widget_set_can_target(peek, FALSE);
    GtkWidget *pic = gtk_picture_new(), *l1 = gtk_label_new(NULL), *l2 = gtk_label_new(NULL);
    gtk_picture_set_can_shrink(GTK_PICTURE(pic), FALSE);
    gtk_widget_set_overflow(pic, GTK_OVERFLOW_HIDDEN);
    GtkWidget *ls[] = {l1, l2};
    gtk_box_append(GTK_BOX(peek), pic);
    for (int i = 0; i < 2; i++) {
        gtk_label_set_xalign(GTK_LABEL(ls[i]), 0);
        gtk_label_set_ellipsize(GTK_LABEL(ls[i]), PANGO_ELLIPSIZE_END);
        gtk_label_set_max_width_chars(GTK_LABEL(ls[i]), 38);
        gtk_box_append(GTK_BOX(peek), ls[i]);
    }
    gtk_widget_add_css_class(l2, "leise");
    g_object_set_data(G_OBJECT(peek), "bild", pic);
    g_object_set_data(G_OBJECT(peek), "titel", l1);
    g_object_set_data(G_OBJECT(peek), "unten", l2);

    GtkEventController *keys = gtk_event_controller_key_new();
    gtk_event_controller_set_propagation_phase(keys, GTK_PHASE_CAPTURE);
    g_signal_connect(keys, "key-pressed", G_CALLBACK(on_key), NULL);
    gtk_widget_add_controller(win, keys);
}

static void activate(GApplication *a, gpointer p) {
    if (win) return gtk_window_present(GTK_WINDOW(win));
    tabs = g_ptr_array_new(), jars = g_ptr_array_new(), closed = g_ptr_array_new_with_free_func(g_free);
    data_dir = g_build_filename(g_get_user_data_dir(), "lucent-browser", NULL);
    g_mkdir_with_parents(data_dir, 0700);
    g_autofree char *cdir = g_build_filename(g_get_user_config_dir(), "lucent", NULL);
    g_mkdir_with_parents(cdir, 0755);
    conf_path = g_build_filename(cdir, "browser.conf", NULL);
    conf = g_key_file_new();
    g_key_file_load_from_file(conf, conf_path, G_KEY_FILE_KEEP_COMMENTS, NULL);

    add_jar("standard", "Standard", "#8E8E93");
    add_jar("privat", "Privat (merkt sich nichts)", "#BF5AF2");
    char **ids = g_key_file_get_keys(conf, "container", NULL, NULL);
    for (int i = 0; ids && ids[i]; i++) {
        gsize n = 0;
        char **v = g_key_file_get_string_list(conf, "container", ids[i], &n, NULL);
        GdkRGBA c;
        if (n == 2 && gdk_rgba_parse(&c, v[1])) add_jar(ids[i], v[0], v[1]);
        g_strfreev(v);
    }
    g_strfreev(ids);

    // Web-Prozesse räumen früh auf, statt immer weiter zu wachsen
    WebKitMemoryPressureSettings *m = webkit_memory_pressure_settings_new();
    webkit_memory_pressure_settings_set_memory_limit(m, 700);
    webkit_memory_pressure_settings_set_conservative_threshold(m, 0.35);
    webkit_memory_pressure_settings_set_strict_threshold(m, 0.6);
    webkit_memory_pressure_settings_set_poll_interval(m, 15);
    context = g_object_new(WEBKIT_TYPE_WEB_CONTEXT, "memory-pressure-settings", m, NULL);
    webkit_network_session_set_memory_pressure_settings(m);
    webkit_memory_pressure_settings_free(m);
    webkit_web_context_set_cache_model(context, WEBKIT_CACHE_MODEL_DOCUMENT_BROWSER);

    css = gtk_css_provider_new(), user_css = gtk_css_provider_new();
    GdkDisplay *d = gdk_display_get_default();
    gtk_style_context_add_provider_for_display(d, GTK_STYLE_PROVIDER(css), GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
    gtk_style_context_add_provider_for_display(d, GTK_STYLE_PROVIDER(user_css), GTK_STYLE_PROVIDER_PRIORITY_USER);
    g_autofree char *own = g_build_filename(cdir, "browser.css", NULL);
    if (g_file_test(own, G_FILE_TEST_EXISTS)) gtk_css_provider_load_from_path(user_css, own);

    build();
    layout();
    show_state();
    gtk_window_present(GTK_WINDOW(win));
    g_timeout_add_seconds(60, nap, NULL);
    load_filter();
}

static void open_files(GApplication *a, GFile **f, int n, const char *hint, gpointer p) {
    g_autoptr(GPtrArray) v = g_ptr_array_new();
    for (int i = 0; i < n; i++) g_ptr_array_add(v, g_file_get_uri(f[i]));
    g_ptr_array_add(v, NULL);
    g_strfreev(wanted);
    wanted = (char **)g_ptr_array_steal(v, NULL);
    activate(a, NULL);
    if (ready) open_wanted();
}

#ifdef TEST
static int test(void) {
    conf = g_key_file_new();
    const char *t[][2] = {
        {"example.org", "https://example.org"}, {" example.org/a?b=c d", "https://duckduckgo.com/?q=example.org%2Fa%3Fb%3Dc%20d"},
        {"http://x", "http://x"}, {"localhost:8080", "http://localhost:8080"}, {"was ist rust", "https://duckduckgo.com/?q=was%20ist%20rust"},
        {"javascript:alert(1)", "https://duckduckgo.com/?q=javascript%3Aalert%281%29"}, {"wort", "https://duckduckgo.com/?q=wort"},
        {"ich@example.org", "https://duckduckgo.com/?q=ich%40example.org"}, {"ende.", "https://duckduckgo.com/?q=ende."},
    };
    for (guint i = 0; i < G_N_ELEMENTS(t); i++) {
        g_autofree char *u = to_uri(t[i][0]);
        if (!g_str_equal(u, t[i][1])) g_error("%s -> %s statt %s", t[i][0], u, t[i][1]);
    }
    g_print("Adressen: ok\n");
    return 0;
}
#endif

int main(int argc, char **argv) {
#ifdef TEST
    return test();
#endif
    app = gtk_application_new("de.vitreos.browser", G_APPLICATION_HANDLES_OPEN);
    g_signal_connect(app, "activate", G_CALLBACK(activate), NULL);
    g_signal_connect(app, "open", G_CALLBACK(open_files), NULL);
    return g_application_run(G_APPLICATION(app), argc, argv);
}
