package com.mojang.authlib.yggdrasil;

import java.net.IDN;
import java.net.URI;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;

public class TextureUrlChecker {
    private static final Set<String> ALLOWED_SCHEMES =
        Collections.unmodifiableSet(new HashSet<>(Arrays.asList("http", "https")));
    private static final List<String> ALLOWED_DOMAINS =
        Collections.unmodifiableList(Arrays.asList(".minecraft.net", ".mojang.com"));
    private static final List<String> BLOCKED_DOMAINS =
        Collections.unmodifiableList(Arrays.asList(
            "bugs.mojang.com",
            "education.minecraft.net",
            "feedback.minecraft.net"
        ));

    public static boolean isAllowedTextureDomain(String url) {
        if (url == null) {
            return false;
        }
        String port = System.getProperty("nebula.skin.port");
        if (port != null
            && !port.isEmpty()
            && url.startsWith("http://127.0.0.1:" + port + "/nebula-skin/")) {
            return true;
        }
        URI uri;
        try {
            uri = new URI(url).normalize();
        } catch (Exception ignored) {
            return false;
        }
        String scheme = uri.getScheme();
        if (scheme == null || !ALLOWED_SCHEMES.contains(scheme)) {
            return false;
        }
        String host = uri.getHost();
        if (host == null) {
            return false;
        }
        String unicodeHost = IDN.toUnicode(host);
        String domain = unicodeHost.toLowerCase(Locale.ROOT);
        if (!domain.equals(unicodeHost)) {
            return false;
        }
        if (!isDomainOnList(domain, ALLOWED_DOMAINS)) {
            return false;
        }
        return !isDomainOnList(domain, BLOCKED_DOMAINS);
    }

    private static boolean isDomainOnList(String domain, List<String> list) {
        for (String allowed : list) {
            if (domain.endsWith(allowed)) {
                return true;
            }
        }
        return false;
    }
}
