# SafeEat 2.1.0

**Servidor en producción desde el 28-12-2026** (`16401613b637`, migraciones 019 y 020), probada antes en el móvil por cable. Actualizado el mismo día a `c11085c703ed` (migración 021): consulta automática a ChatGPT. El 29-12-2026, a `04d3fb93a941` (sin migraciones; copia `safeeat-20261229T022636Z.dump`): respuestas concretas de ChatGPT y reglas 2026.12.29. Apps 2.1.2 publicadas ese día. No se ha desplegado en preproducción, por decisión del propietario.

## Publicado: apps 2.1.2

Quita el cuadro ámbar que salía bajo cualquier respuesta de la IA. Lo demás (decir qué se ha encontrado y dónde) está en el servidor y vale también para apps anteriores. Pantalla vista en un navegador con un servidor local; sin probar en un móvil Android ni en un iPhone.

- **iPhone (SideStore):** `SafeEat-2.1.2-production.ipa`, 11.688.538 bytes, `CFBundleVersion` 21201, SHA-256 `8f8137b936ece88595a899aa840847fdf7398975c4c2d988dabb0fa4fb2250b1`.
- **Android:** `SafeEat-2.1.2-production.apk` y `SafeEat-latest.apk`, 14.107.628 bytes, versionCode 2000051, run 52432881996, SHA-256 `dbf7815f9d304656ab105407cfea8eaf016ae7d045184702155d5346bd781cb8`. Mismo certificado de siempre.
- **Copias de lo anterior:** `*.bak-2.1.1-20261229`; el enlace `releases/latest.apk` apuntaba a `SafeEat-2.1.1.apk`, que sigue ahí.

## Publicado: apps 2.1.1

Solo cambian los textos al escanear un producto en duda («Preguntando a ChatGPT…», «Analizado por ChatGPT»). Probado antes en el móvil por cable, contra un servidor local, con las pipas 8413164022924.

- **iPhone (SideStore):** `SafeEat-2.1.1-production.ipa`, 11.688.138 bytes, `CFBundleVersion` 21101, SHA-256 `d32ce63a0de81b6bc0be2369b1164feecbb8f2da8f33e1794462ff6247c5c362`. Sin probar en un iPhone real.
- **Android:** `SafeEat-2.1.1-production.apk` y `SafeEat-latest.apk`, 14.107.628 bytes, versionCode 2000049, run 52360124905, SHA-256 `9b65727ad9339fd76d0572364f91a58475766c1d175a28461f88d922eacde6ea`. Mismo certificado de siempre.
- **Copias de lo anterior:** `*.bak-2.1.0-20261228`; el enlace `releases/latest.apk` apuntaba a `SafeEat-2.1.0.apk`, que sigue ahí.

## Publicado: 2.1.0

- **iPhone (SideStore):** `SafeEat-2.1.0-production.ipa`, 11.687.810 bytes, `CFBundleVersion` 21001, SHA-256 `f96fd70ff44cc3f383c07238b8f0862e0396616054409c1e415712db0a0bfcbd`. Sin probar en un iPhone real.
- **Android:** `SafeEat-2.1.0-production.apk` y `SafeEat-latest.apk`, 14.107.628 bytes, versionCode 2000048, run 52306332692, SHA-256 `96a23346ee53f486626ef93ca9ee2e21336c515baf3f01700e4801fc3cb7ecd4`. Firmado con el certificado de siempre (`fac61745…3b9c`): se instala encima.
- **Copias de lo anterior:** `*.bak-2.0.5-20261228` junto a cada fichero; nginx en `safeeat-funnel.conf.before-210`; base de datos en `backups/postgres/safeeat-20261228T132957Z.dump`.
- **Tareas del servidor:** `safeeat-restaurants.timer` (domingos) y `safeeat-gluten-free.timer` (día 1 de cada mes).
- **Datos:** 1.876 locales con una página que habla de opciones sin gluten.
- **Foto con ChatGPT:** encendida el 28-12-2026 (`labelReader: true`), con la sesión del propietario en el volumen `safeeat_codex-login`. Para apagarla: quitar `AI_PHOTO_URL` del `.env` de producción y volver a desplegar. Volver a ejecutar `codex login` borra la sesión anterior aunque no se termine.

## Aviso de actualización en Android

Desde el 29-12-2026: release pública [v2.1.2](https://github.com/A1VAR0W/SafeEat/releases/tag/v2.1.2) y `releases/latest.json` con versionCode 2000051 (copia: `latest.json.bak-2.1.1-20261229`). Lo ven las apps de producción anteriores; las de preproducción leen otro fichero y hay que actualizarlas a mano. La ventana de aviso no se ha visto en un móvil con esta versión.

## Foto de ingredientes con ChatGPT

- La foto la lee ChatGPT con la sesión iniciada en el servidor (la de quien hace las fotos: OpenAI no permite que otra persona use la cuenta), a través del programa oficial Codex CLI. No usa ninguna API de pago ni automatiza la página web de ChatGPT. Cada foto es una sesión nueva que no se guarda en el servidor (`codex exec --ephemeral`).
- Solo la ven las cuentas de confianza. Se puede apagar en la misma pantalla con «Leer con ChatGPT».
- ChatGPT solo copia el texto. El veredicto lo dan las reglas de SafeEat: el resultado sale al momento con «Analizado por ChatGPT»: rojo o ámbar solo si se ve gluten o trazas, azul («No se ha encontrado gluten», nunca «apto») si se ha leído la etiqueta entera y las reglas conocen todos los ingredientes, y gris si falta parte o hay un ingrediente dudoso. Para guardarlo con su código hay que comparar el texto con la etiqueta.
- Las reglas (2026.12.28) reconocen ya «jarabe de glucosa», los E con sufijo («E-500ii»), el glutamato monosódico y el dióxido de silicio, que salían como desconocidos.
- Usa el modelo pequeño de la cuenta (`gpt-6-luna`), que gasta menos cupo (`MODEL` en `label_reader.rs`).
- Si ChatGPT no responde o el plan ha llegado a su límite, la foto se lee en el móvil, como hasta ahora.

- Si la foto viene de un código escaneado y ella ha comparado el texto, el producto se guarda con su código, su texto y su foto. El siguiente escaneo responde desde la base de datos, sin foto y sin ChatGPT. Lo guardado puede avisar de gluten, pero nunca sale como «sin gluten» confirmado: para eso está su propio veredicto.

## Consulta automática a ChatGPT al escanear

- Si un producto con ficha en Open Food Facts sale en duda y quien lo abre tiene una cuenta de confianza, el servidor pregunta solo a ChatGPT: copia las fotos públicas del envase y busca su ficha en internet. Tarda unos 20-30 segundos y se guarda 30 días para todos (`product_lookups`, migración 021).
- Las reglas de SafeEat deciden con lo copiado (ver `SAFETY.md`). Una página web puede avisar, pero nunca tranquilizar: eso solo lo hace una foto reciente del envase.
- Codex busca en internet con otro programa, `codex-code-mode-host`, que va en la imagen `photo-ai`. Sin él todas las búsquedas salían vacías; ahora una búsqueda que falla no se guarda como «no hay nada».
- Probado en el servidor el 28-12-2026: fotos en 17 s, webs en 15-21 s, 95 MB de 512. Sin probar desde la app con una cuenta de confianza.
- Los textos «Preguntando a ChatGPT…» y «Analizado por ChatGPT» al escanear salen desde la app 2.1.1; la 2.1.0 enseña la misma respuesta con los textos anteriores.

## Reseñas de restaurantes

- Tres preguntas opcionales: freidora aparte, cocina o utensilios separados y si el personal sabía del tema. Con una contestada no hace falta escribir nada.
- «Me sentó mal»: quita la recomendación del sitio (pasa a «Sin datos», nunca sigue como opción sin gluten) y sale un aviso en su ficha, sin decir quién lo escribió. Una freidora o cocina compartida también sale como aviso. Las versiones anteriores de la app ven los avisos en «¿En qué se basa?».
- «He comido aquí» abre el formulario con lo que ya hubiera contestado esa persona, para no perderlo al guardar otra vez.
- Migración 020 (solo añade columnas).

## Tarjeta, invitación y productos

- «Tarjeta para el restaurante»: explica la celiaquía y qué pedir a la cocina en español, inglés, francés, italiano, alemán, portugués y catalán. Va dentro de la app y funciona sin conexión.
- «Invitar a otra persona celíaca» comparte la página de descargas. El enlace no dice quién invita.
- «Buscar parecidos sin gluten» en la ficha de un producto que no lo sea: busca el mismo tipo de producto entre los que declaran ser sin gluten.
- Aviso al abrir la app, en Guardados y en la ficha cuando cambian los ingredientes o el resultado de un producto guardado. El servidor vuelve a pedir los guardados que llevan más de 7 días sin actualizar (5 por visita). No hay notificaciones con la app cerrada.
- Corregido: la app se bloqueaba si las listas de Guardados llegaban antes que sus productos.

## Pantallas más sencillas

- Inicio: escanear, un solo buscador (nombre o código), foto, tarjeta y los últimos productos. La invitación pasa a la cuenta.
- Producto y restaurante: lo importante arriba; las pruebas y el origen de los datos, plegados. El formulario de reseña sale al pulsar «He comido aquí».

## Mapa sin conexión

- El botón de descarga del mapa guarda la zona que se ve (calles y hasta 2.500 restaurantes, unos 20 MB en el centro de Madrid). Solo una zona a la vez; si es demasiado grande pide acercarse.
- Sin conexión se ve esa zona con su fecha. Los sitios con opciones sin gluten de toda España se guardan solos. La ficha completa de un restaurante necesita conexión.

## iPhone sin Mac

- `scripts/build-ios.ps1` compila la IPA en Windows con Docker y xtool.

## Mapa

- Sin burbujas ni números: cada sitio sale con su icono y su nombre cuando cabe, primero los más conocidos, y al acercarse aparecen los demás.
- Colores claros al estilo de los mapas actuales, modo oscuro, nombres en español y punto azul en tu posición.
- Los sitios con opciones sin gluten son pines azules y se ven desde cualquier distancia (`GET /restaurants/gluten-free`).
- Búsqueda y filtros arriba; la lista queda recogida abajo.
- En zonas con muchos locales, el servidor reparte los más conocidos por toda la zona (`spread=true`) y la app pide el resto al acercarse.

## Restaurantes sin gluten

- La etiqueta «sin gluten» de OpenStreetMap ya no cuenta: solo se usan nombre, dirección y posición.
- Fuentes nuevas, siempre con enlace en la ficha: la web del propio local y páginas de celíacos, asociaciones y blogs (`find-gluten-free`, tabla `restaurant_web_sources`, migración 019). Ninguna hace que un sitio salga como «100 % sin gluten».
- Los sitios recomendados por celíacos en una de esas páginas, o en una reseña de SafeEat, salen en «Con opciones sin gluten» con la etiqueta «Según una reseña».
- No cuentan una cerveza o una salsa de soja sin gluten: con eso no se come.
- Si la web de una cadena dice que solo algunos de sus locales tienen opciones («Locales gluten free», «Tiendas para celíacos»), no se marca ninguno.
- Goiko y Grosso Napoletano tienen locales sin gluten y otros que no lo son. Los suyos están en una lista hecha a mano (`gluten_free_branches.rs`: 2 Goiko Gluten Free y 17 Grosso «Senza Glutine», cada uno con su página). Los demás locales de esas cadenas no salen por la web de la cadena. La lista hay que revisarla cuando abran o cierren alguno; si su página desaparece, el local deja de contar a los 100 días.
- Se entienden también el catalán, el gallego y el euskera («sense gluten», «sen glute», «glutenik gabe»).
- Zonas: Comunidad de Madrid, Extremadura y Córdoba completas; en el resto de España, solo las webs de los locales.
- Tarea mensual: `safeeat-gluten-free.timer`.
- Los filtros cambian los pines al instante y, si no hay ninguno a la vista, el mapa va a los más cercanos.

## Google Maps

- No se copian sus datos (sus condiciones lo prohíben) ni se usa su API, que pide una tarjeta.
- La ficha abre la ruta y la página del sitio en Google Maps. Al escribir una reseña, «Lo pone en Google Maps» rellena la nota.

## Enlaces

- Los enlaces a otras webs y a Google Maps se abren fuera de la app: antes, en Android, la página ocupaba el sitio de SafeEat sin forma de volver.
- Con MindGarden activo en el mismo móvil, el navegador por defecto tiene que ser Chrome: MindGarden cierra los demás.
