# Guía de KVNCS

## Modos (botón Mode)
- Local network only: Remmina u otro visor VNC a IP:puerto.
- Internet: random URL: Cloudflare sin cuenta. La URL cambia al reconectar.
- Internet: my domain: Cloudflare con URL fija. Necesita cuenta y dominio.
- Internet: Remmina (bore): el cliente solo necesita Remmina y la clave SSH (ver abajo). Sin cuentas ni navegador.

## Casilla Web (modos Cloudflare)
- Marcada: el cliente abre la URL en el navegador.
- Desmarcada: el cliente necesita cloudflared:
  cloudflared access tcp --hostname URL \
    --url localhost:5901

## Modo bore: Remmina por túnel SSH
bore.pub es un relé público de terceros. Por eso solo expone SSH con clave: el VNC viaja cifrado dentro. Nunca conectes VNC directamente a bore.pub.

1. Pulsa Start. Se crea la clave privada ~/kvncs_key (una sola vez).
2. Antes de irte, pasa esa clave a tu PC: conéctate por la red local, ábrela en un editor, cópiala, pégala en un archivo del PC
   Luego, en el PC, ejecuta:
   chmod 600 kvncs_key
   ssh-keygen -p -f kvncs_key
3. Perfil VNC de Remmina: Servidor 127.0.0.1:PUERTO+1 (lo muestra la GUI, por defecto 5901) y la contraseña VNC.
4. Pestaña Túnel SSH: activar, Personalizado bore.pub:NNNNN, usuario root, autenticación por archivo de identidad: tu clave.
5. La primera vez, comprueba la huella del servidor.
   La puedes ver en el móvil con:
   ssh-keygen -lf ~/.config/kvncs/host_key.pub

Para revocar una clave: borra ~/.config/kvncs/authorized_keys y vuelve a pulsar Start.
La dirección bore puede cambiar al reconectar; está en ~/.config/kvncs/url.txt

## 1. Crear la cuenta de Cloudflare
1. Entra en https://dash.cloudflare.com/sign-up
2. Pon tu correo y una contraseña, y verifica el correo.
3. Guarda esas credenciales en un gestor de contraseñas. KVNCS nunca las pide.

## 2. Añadir un dominio (imprescindible para la URL fija)
1. Si no tienes dominio, compra uno (en Cloudflare Registrar o en otro sitio). Suele costar dinero cada año.
2. Si lo compraste fuera, añádelo en el panel de Cloudflare, elige el plan Free y cambia los nameservers en tu proveedor por los que te indique Cloudflare.
3. Espera a que el dominio aparezca como Active.

## 3. Iniciar sesión desde la GUI
1. Pulsa CF login.
2. Si no se abre el navegador, copia la dirección del archivo ~/.config/kvncs/login-url.txt.
3. Entra en tu cuenta, elige tu dominio y pulsa Authorize.
4. La GUI mostrará "Logged in". La sesión queda guardada en ~/.cloudflared/cert.pem: no hay que repetirla. No compartas ese archivo.

## 4. Crear la URL fija
1. En Your hostname escribe un subdominio, por ejemplo vnc.tudominio.com
2. Elige el modo Internet: my domain.
3. Pon la contraseña (8 caracteres), marca Remember password y pulsa Start.
4. Desde cualquier PC abre https://vnc.tudominio.com

## 5. Muy recomendable: Cloudflare Access
Pide un código por correo antes de llegar a tu móvil.
1. Panel de Cloudflare > Zero Trust > Access controls > Applications.
2. Create new application > Self-hosted and private > Add public hostname.
3. Escribe el mismo hostname.
4. Crea una política Allow solo con tu correo y guarda.

## Recordar contraseña
Con Remember password marcado, la contraseña queda guardada (ofuscada, no cifrada de forma segura) y puedes dejar el campo vacío. Apúntala también en tu gestor: la necesitas en el navegador.

## Antes de irte de casa
Prueba la URL desde otra red, deja el móvil cargando, KVNCS abierto, Auto-reconnect marcado y Kyanite sin restricción de batería.
