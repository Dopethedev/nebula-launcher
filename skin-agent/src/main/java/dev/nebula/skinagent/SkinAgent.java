package dev.nebula.skinagent;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.Instrumentation;
import java.security.ProtectionDomain;

public final class SkinAgent {
    private SkinAgent() {}

    public static void premain(String args, Instrumentation inst) {
        String port = System.getProperty("nebula.skin.port");
        if (port == null || port.isEmpty()) {
            return;
        }
        final byte[] checkerBytes = loadResourceBytes("/dev/nebula/skinagent/TextureUrlChecker.class.bin");
        if (checkerBytes == null) {
            return;
        }
        inst.addTransformer(new ClassFileTransformer() {
            @Override
            public byte[] transform(
                ClassLoader loader,
                String className,
                Class<?> classBeingRedefined,
                ProtectionDomain protectionDomain,
                byte[] classfileBuffer
            ) {
                if ("com/mojang/authlib/yggdrasil/TextureUrlChecker".equals(className)) {
                    return checkerBytes;
                }
                return null;
            }
        });
    }

    private static byte[] loadResourceBytes(String path) {
        try (InputStream in = SkinAgent.class.getResourceAsStream(path)) {
            if (in == null) {
                return null;
            }
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buf = new byte[4096];
            int n;
            while ((n = in.read(buf)) >= 0) {
                out.write(buf, 0, n);
            }
            return out.toByteArray();
        } catch (Exception ignored) {
            return null;
        }
    }
}
