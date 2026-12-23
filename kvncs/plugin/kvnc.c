/* Remmina protocols for KyaniteDesktop VNC Server: direct, Cloudflare, bore+SSH and web. */
#include <gtk/gtk.h>
#include <gvnc.h>
#include <vncdisplay.h>
#include <remmina/plugin.h>

static RemminaPluginService *api;
enum { DIRECT, CLOUDFLARE, BORE, WEB };

typedef struct {
    RemminaProtocolWidget *gp;
    GtkWidget *vnc;
    GSubprocess *tunnel;
    guint timer, tries, port;
    char *host;
    gboolean opened, closed;
} Kvnc;

static Kvnc *state(RemminaProtocolWidget *gp) { return g_object_get_data(G_OBJECT(gp), "kvnc"); }
static int mode(RemminaProtocolWidget *gp) {
    const char *p = api->file_get_string(api->protocol_plugin_get_file(gp), "protocol");
    return !g_strcmp0(p, "KVNC-CLOUDFLARE") ? CLOUDFLARE : !g_strcmp0(p, "KVNC-BORE") ? BORE
        : !g_strcmp0(p, "KVNC-WEB") ? WEB : DIRECT;
}

static void finish(Kvnc *k, const char *error) {
    if (k->closed) return;
    k->closed = TRUE;
    if (k->timer) g_source_remove(k->timer);
    k->timer = 0;
    if (k->tunnel) { g_subprocess_force_exit(k->tunnel); g_clear_object(&k->tunnel); }
    if (error) api->protocol_plugin_set_error(k->gp, "%s", error);
    api->protocol_plugin_signal_connection_closed(k->gp);
}

/* Ask for the password when the profile has none saved. */
static char *ask_password(void) {
    GtkWidget *d = gtk_dialog_new_with_buttons("VNC password", NULL, GTK_DIALOG_MODAL, "Cancel", GTK_RESPONSE_CANCEL, "Connect", GTK_RESPONSE_OK, NULL);
    GtkWidget *e = gtk_entry_new();
    gtk_entry_set_visibility(GTK_ENTRY(e), FALSE);
    gtk_entry_set_activates_default(GTK_ENTRY(e), TRUE);
    gtk_dialog_set_default_response(GTK_DIALOG(d), GTK_RESPONSE_OK);
    gtk_container_add(GTK_CONTAINER(gtk_dialog_get_content_area(GTK_DIALOG(d))), e);
    gtk_widget_show_all(d);
    char *pw = gtk_dialog_run(GTK_DIALOG(d)) == GTK_RESPONSE_OK ? g_strdup(gtk_entry_get_text(GTK_ENTRY(e))) : NULL;
    gtk_widget_destroy(d);
    return pw;
}

static void on_credential(VncDisplay *vnc, GValueArray *list, Kvnc *k) {
    char *pw = g_strdup(api->file_get_string(api->protocol_plugin_get_file(k->gp), "password"));
    for (guint i = 0; i < list->n_values; i++)
        if (g_value_get_enum(g_value_array_get_nth(list, i)) == VNC_DISPLAY_CREDENTIAL_PASSWORD && (!pw || !*pw)) {
            g_free(pw);
            pw = ask_password();
        }
    for (guint i = 0; i < list->n_values; i++) {
        int type = g_value_get_enum(g_value_array_get_nth(list, i));
        if (type == VNC_DISPLAY_CREDENTIAL_PASSWORD) vnc_display_set_credential(vnc, type, pw ? pw : "");
        else if (type == VNC_DISPLAY_CREDENTIAL_CLIENTNAME) vnc_display_set_credential(vnc, type, "remmina");
    }
    g_free(pw);
}
static void on_ready(VncDisplay *vnc, Kvnc *k) {
    k->opened = TRUE;
    if (vnc) {
        api->protocol_plugin_set_width(k->gp, vnc_display_get_width(vnc));
        api->protocol_plugin_set_height(k->gp, vnc_display_get_height(vnc));
    } api->protocol_plugin_signal_connection_opened(k->gp);
}
static void on_auth_failure(VncDisplay *vnc, const char *why, Kvnc *k) { finish(k, "Wrong VNC password"); }
static void on_gone(VncDisplay *vnc, Kvnc *k) {
    finish(k, k->opened ? NULL : "Could not connect. Check the address and that the server is running.");
}

/* Wait until the local end of the tunnel accepts connections, then open VNC. */
static gboolean port_in_use(guint port) {
    GSocketListener *l = g_socket_listener_new();
    GSocketAddress *a = g_inet_socket_address_new_from_string("127.0.0.1", port);
    gboolean free = g_socket_listener_add_address(l, a, G_SOCKET_TYPE_STREAM, G_SOCKET_PROTOCOL_TCP, NULL, NULL, NULL);
    g_socket_listener_close(l);
    g_object_unref(a);
    g_object_unref(l);
    return !free;
}

static gboolean wait_tunnel(gpointer data) {
    Kvnc *k = data;
    if (g_subprocess_get_identifier(k->tunnel) == NULL || ++k->tries > 60) {
        k->timer = 0;
        finish(k, "The tunnel failed. Check the address and the SSH key; run remmina in a terminal for details.");
        return G_SOURCE_REMOVE;
    }
    /* A test connection would reach the server and take the login slot. */
    if (!port_in_use(k->port)) return G_SOURCE_CONTINUE;
    char *port = g_strdup_printf("%u", k->port);
    vnc_display_open_host(VNC_DISPLAY(k->vnc), "127.0.0.1", port);
    g_free(port);
    k->timer = 0;
    return G_SOURCE_REMOVE;
}

static void reaped(GObject *p, GAsyncResult *r, gpointer d) { g_subprocess_wait_finish(G_SUBPROCESS(p), r, NULL); }

static void start_cloudflared(Kvnc *k) {
    GError *error = NULL;
    char *local = g_strdup_printf("127.0.0.1:%u", k->port);
    k->tunnel = g_subprocess_new(G_SUBPROCESS_FLAGS_NONE, &error, "cloudflared", "access", "tcp", "--hostname", k->host, "--url", local, NULL);
    g_free(local);
    if (!k->tunnel) { finish(k, error->message); g_clear_error(&error); return; }
    g_subprocess_wait_async(k->tunnel, NULL, reaped, NULL);
    k->timer = g_timeout_add(500, wait_tunnel, k);
}

/* Put "IP name" in /etc/hosts when we may (Kyanite runs as root), replacing older lines for that name. */
static void pin_host(const char *ip, const char *name) {
    char *old = NULL;
    if (!g_file_get_contents("/etc/hosts", &old, NULL, NULL)) return;
    FILE *f = fopen("/etc/hosts", "w");
    if (f) {
        char **lines = g_strsplit(old, "\n", -1), *tail = g_strconcat(" ", name, NULL);
        for (int i = 0; lines[i]; i++)
            if (*lines[i] && !g_str_has_suffix(lines[i], tail)) fprintf(f, "%s\n", lines[i]);
        fprintf(f, "%s %s\n", ip, name);
        fclose(f);
        g_strfreev(lines);
        g_free(tail);
    }
    g_free(old);
}

static void resolved(GObject *source, GAsyncResult *result, gpointer data) {
    Kvnc *k = data;
    RemminaProtocolWidget *gp = k->gp;
    char *out = NULL;
    g_subprocess_communicate_utf8_finish(G_SUBPROCESS(source), result, &out, NULL, NULL);
    if (!k->closed) {
        if (out && g_hostname_is_ip_address(g_strstrip(out))) {
            g_message("Kyanite VNC: %s is %s", k->host, out);
            pin_host(out, k->host);
        }
        /* Without an answer, cloudflared still tries with the system DNS. */
        start_cloudflared(k);
    }
    g_free(out);
    g_object_unref(gp);
}

/* DNS over HTTPS: a fresh quick-tunnel name is often missing from the normal DNS. */
static const char *RESOLVE =
    "for i in 1 2 3 4 5; do for u in https://cloudflare-dns.com/dns-query https://dns.google/resolve; do "
    "ip=$(curl -s -m 5 -H 'accept: application/dns-json' \"$u?name=$1&type=A\" | jq -r '[.Answer[]? | select(.type == 1) | .data][0] // empty'); "
    "if [ -n \"$ip\" ]; then echo \"$ip\"; exit 0; fi; done; sleep 2; done; exit 1";

static gboolean open_connection(RemminaProtocolWidget *gp) {
    Kvnc *k = state(gp);
    RemminaFile *file = api->protocol_plugin_get_file(gp);
    const char *server = api->file_get_string(file, "server");
    int m = mode(gp);
    if (!server || !*server || *server == '-') { finish(k, "Fill in the server field"); return TRUE; }
    if (m == WEB) {
        const char *rest = strstr(server, "://");
        char *url = g_strconcat("https://", rest ? rest + 3 : server, NULL);
        gboolean ok = gtk_show_uri_on_window(NULL, url, GDK_CURRENT_TIME, NULL);
        if (!ok) { finish(k, "No web browser found"); g_free(url); return TRUE; }
        GtkWidget *label = gtk_label_new(url);
        gtk_label_set_selectable(GTK_LABEL(label), TRUE);
        gtk_container_add(GTK_CONTAINER(gp), label);
        gtk_widget_show(label);
        g_free(url);
        on_ready(NULL, k);
        return TRUE;
    }
    /* "host:port" for direct and bore, a bare name for Cloudflare. */
    const char *colon = strrchr(server, ':');
    char *host = colon ? g_strndup(server, colon - server) : g_strdup(server);
    const char *port = colon ? colon + 1 : "5900";
    if (m == DIRECT) {
        vnc_display_open_host(VNC_DISPLAY(k->vnc), host, port);
        g_free(host);
        return TRUE;
    }
    GSocketListener *l = g_socket_listener_new();
    k->port = g_socket_listener_add_any_inet_port(l, NULL, NULL);
    g_object_unref(l);
    GError *error = NULL;
    GSubprocessLauncher *run = g_subprocess_launcher_new(G_SUBPROCESS_FLAGS_NONE);
    if (m == CLOUDFLARE) {
        const char *name = strstr(server, "://") ? strstr(server, "://") + 3 : server;
        g_free(k->host);
        k->host = g_strstrip(g_strndup(name, strcspn(name, "/")));
        g_object_unref(run);
        g_free(host);
        GSubprocess *dns = g_subprocess_new(G_SUBPROCESS_FLAGS_STDOUT_PIPE, &error, "sh", "-c", RESOLVE, "sh", k->host, NULL);
        if (!dns) { g_clear_error(&error); start_cloudflared(k); return TRUE; }
        g_object_ref(k->gp);
        g_subprocess_communicate_utf8_async(dns, NULL, NULL, resolved, k);
        g_object_unref(dns);
        return TRUE;
    } else {
        const char *key = api->file_get_string(file, "kvnc_key"), *vport = api->file_get_string(file, "kvnc_vncport");
        char *forward = g_strdup_printf("127.0.0.1:%u:127.0.0.1:%s", k->port, vport && *vport ? vport : "5901");
        /* The server key is remembered per client key, whatever port bore gives. */
        char *alias = g_strdup_printf("HostKeyAlias=kvnc-%u", g_str_hash(key ? key : ""));
        g_subprocess_launcher_setenv(run, "SSH_ASKPASS_REQUIRE", "force", TRUE);
        k->tunnel = g_subprocess_launcher_spawn(run, &error, "ssh", "-N", "-i", key ? key : "", "-o", "IdentitiesOnly=yes",
            "-o", "StrictHostKeyChecking=accept-new", "-o", alias, "-o", "ExitOnForwardFailure=yes",
            "-o", "ServerAliveInterval=30", "-p", port, "-L", forward, "-l", "root", "--", host, NULL);
        g_free(forward);
        g_free(alias);
    }
    g_object_unref(run);
    g_free(host);
    if (!k->tunnel) { finish(k, error->message); g_clear_error(&error); return TRUE; }
    g_subprocess_wait_async(k->tunnel, NULL, reaped, NULL);
    k->timer = g_timeout_add(1000, wait_tunnel, k);
    return TRUE;
}

static void destroy(gpointer data) {
    Kvnc *k = data;
    if (k->timer) g_source_remove(k->timer);
    if (k->tunnel) { g_subprocess_force_exit(k->tunnel); g_object_unref(k->tunnel); }
    g_free(k->host);
    g_free(k);
}

static void init(RemminaProtocolWidget *gp) {
    Kvnc *k = g_new0(Kvnc, 1);
    k->gp = gp;
    g_object_set_data_full(G_OBJECT(gp), "kvnc", k, destroy);
    if (mode(gp) == WEB) return;
    k->vnc = vnc_display_new();
    vnc_display_set_scaling(VNC_DISPLAY(k->vnc), TRUE);
    vnc_display_set_keep_aspect_ratio(VNC_DISPLAY(k->vnc), TRUE);
    gtk_widget_set_hexpand(k->vnc, TRUE);
    gtk_widget_set_vexpand(k->vnc, TRUE);
    api->protocol_plugin_set_expand(gp, TRUE);
    gtk_container_add(GTK_CONTAINER(gp), k->vnc);
    gtk_widget_show(k->vnc);
    api->protocol_plugin_register_hostkey(gp, k->vnc);
    g_signal_connect(k->vnc, "vnc-auth-credential", G_CALLBACK(on_credential), k);
    g_signal_connect(k->vnc, "vnc-initialized", G_CALLBACK(on_ready), k);
    g_signal_connect(k->vnc, "vnc-auth-failure", G_CALLBACK(on_auth_failure), k);
    g_signal_connect(k->vnc, "vnc-disconnected", G_CALLBACK(on_gone), k);
}

static gboolean close_connection(RemminaProtocolWidget *gp) {
    Kvnc *k = state(gp);
    if (k->vnc) {
        g_signal_handlers_disconnect_by_data(k->vnc, k);
        if (vnc_display_is_open(VNC_DISPLAY(k->vnc))) vnc_display_close(VNC_DISPLAY(k->vnc));
    }
    finish(k, NULL);
    return FALSE;
}

#define TEXT(t, n, l) { REMMINA_PROTOCOL_SETTING_TYPE_##t, n, l, FALSE, NULL, NULL, NULL, NULL }
#define END TEXT(END, NULL, NULL)
static const RemminaProtocolSetting direct[] = { TEXT(TEXT, "server", "Phone IP:port"), TEXT(PASSWORD, "password", "VNC password"), END };
static const RemminaProtocolSetting cloud[] = { TEXT(TEXT, "server", "Cloudflare name"), TEXT(PASSWORD, "password", "VNC password"), END };
static const RemminaProtocolSetting bore[] = { TEXT(TEXT, "server", "bore.pub:port"), TEXT(PASSWORD, "password", "VNC password"),
    TEXT(FILE, "kvnc_key", "Key file (kvncs_key)"), TEXT(TEXT, "kvnc_vncport", "VNC port (5901)"), END };
static const RemminaProtocolSetting web[] = { TEXT(TEXT, "server", "Link"), END };

#define PROTOCOL(id, text, settings) { REMMINA_PLUGIN_TYPE_PROTOCOL, id, text, NULL, "1.0", \
    "org.remmina.Remmina-vnc-symbolic", "org.remmina.Remmina-vnc-ssh-symbolic", settings, NULL, \
    REMMINA_PROTOCOL_SSH_SETTING_NONE, NULL, init, open_connection, close_connection }
static RemminaProtocolPlugin protocols[] = {
    PROTOCOL("KVNC-DIRECT", "Kyanite VNC - Same network", direct),
    PROTOCOL("KVNC-CLOUDFLARE", "Kyanite VNC - Cloudflare", cloud),
    PROTOCOL("KVNC-BORE", "Kyanite VNC - bore (SSH)", bore),
    PROTOCOL("KVNC-WEB", "Kyanite VNC - Web browser", web),
};

G_MODULE_EXPORT gboolean remmina_plugin_entry(RemminaPluginService *service) {
    api = service;
    for (guint i = 0; i < G_N_ELEMENTS(protocols); i++)
        if (!service->register_plugin((RemminaPlugin *)&protocols[i])) return FALSE;
    return TRUE;
}
