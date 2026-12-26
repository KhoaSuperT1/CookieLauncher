package com.modrinth.theseus.agent;

import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.util.Base64;
import java.util.Collection;
import java.util.Collections;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;
import java.util.UUID;

public final class OfflineSkinHelper {
    public static final String PROP_UUID = "cookielauncher.offlineSkin.uuid";
    public static final String PROP_NAME = "cookielauncher.offlineSkin.name";
    public static final String PROP_URL = "cookielauncher.offlineSkin.url";
    public static final String PROP_MODEL = "cookielauncher.offlineSkin.model";

    private OfflineSkinHelper() {}

    public static boolean isAllowedOfflineTextureUrl(String url) {
        String configuredUrl = getConfiguredUrl();
        return configuredUrl != null && configuredUrl.equals(url);
    }

    public static Object getOfflinePackedTextures(Object profile) {
        try {
            String configuredUrl = getConfiguredUrl();
            if (configuredUrl == null || !isTargetProfile(profile)) {
                return null;
            }
            if (hasTexturesProperty(profile)) {
                return null;
            }
            UUID uuid = getProfileId(profile);
            String name = getProfileName(profile);
            if (name == null || name.isEmpty()) {
                name = getConfiguredName();
            }
            String payload = buildEncodedTexturesPayload(uuid, name, configuredUrl, getConfiguredModel());
            return createTexturesProperty(resolveClassLoader(profile, null), payload);
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static Object unpackOfflineTextures(Object property) {
        try {
            String configuredUrl = getConfiguredUrl();
            if (configuredUrl == null || property == null) {
                return null;
            }
            String propName = getPropertyName(property);
            if (propName != null && !"textures".equals(propName)) {
                return null;
            }
            String value = getPropertyValue(property);
            if (value == null || value.isEmpty()) {
                return null;
            }
            String decoded = decodeBase64Utf8(value);
            if (decoded == null || !decoded.contains(configuredUrl)) {
                return null;
            }
            String model = decoded.contains("\"model\":\"slim\"") ? "slim" : getConfiguredModel();
            return createModernProfileTextures(resolveClassLoader(property, null), configuredUrl, model);
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static Object getOfflineTexturesModern(Object profile) {
        try {
            String configuredUrl = getConfiguredUrl();
            if (configuredUrl == null || !isTargetProfile(profile)) {
                return null;
            }
            if (hasExternalTexturesProperty(profile, configuredUrl)) {
                return null;
            }
            return createModernProfileTextures(resolveClassLoader(profile, null), configuredUrl, getConfiguredModel());
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static Map<Object, Object> getOfflineTexturesLegacy(Object profile) {
        try {
            String configuredUrl = getConfiguredUrl();
            if (configuredUrl == null || !isTargetProfile(profile)) {
                return null;
            }
            if (hasExternalTexturesProperty(profile, configuredUrl)) {
                return null;
            }
            return createLegacyTexturesMap(resolveClassLoader(profile, null), configuredUrl, getConfiguredModel());
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static Object fetchOfflineProfileModern(UUID profileId) {
        return fetchOfflineProfileModern(null, profileId);
    }

    public static Object fetchOfflineProfileModern(Object self, UUID profileId) {
        try {
            String configuredUrl = getConfiguredUrl();
            UUID configuredUuid = getConfiguredUuid();
            if (configuredUrl == null || configuredUuid == null || !configuredUuid.equals(profileId)) {
                return null;
            }
            ClassLoader loader = resolveClassLoader(self, null);
            String name = getConfiguredName();
            String payload = buildEncodedTexturesPayload(configuredUuid, name, configuredUrl, getConfiguredModel());
            Object property = createTexturesProperty(loader, payload);
            if (property == null) {
                return null;
            }
            Object gameProfile = createGameProfileWithProperty(loader, configuredUuid, name, property);
            if (gameProfile == null) {
                return null;
            }
            Class<?> profileResultClass = Class.forName("com.mojang.authlib.yggdrasil.ProfileResult", true, loader);
            Class<?> gameProfileClass = Class.forName("com.mojang.authlib.GameProfile", true, loader);
            Constructor<?> constructor = profileResultClass.getConstructor(gameProfileClass, Set.class);
            return constructor.newInstance(gameProfile, Collections.emptySet());
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static Object fillOfflineProfileLegacy(Object profile) {
        try {
            String configuredUrl = getConfiguredUrl();
            if (configuredUrl == null || !isTargetProfile(profile)) {
                return null;
            }
            if (hasTexturesProperty(profile)) {
                return null;
            }
            UUID uuid = getProfileId(profile);
            String name = getProfileName(profile);
            if (name == null || name.isEmpty()) {
                name = getConfiguredName();
            }
            String payload = buildEncodedTexturesPayload(uuid, name, configuredUrl, getConfiguredModel());
            Object property = createTexturesProperty(resolveClassLoader(profile, null), payload);
            if (property == null) {
                return null;
            }
            Object properties = getProfileProperties(profile);
            if (properties == null) {
                return null;
            }
            Method putMethod = findPutMethod(properties.getClass());
            if (putMethod == null) {
                return null;
            }
            putMethod.invoke(properties, "textures", property);
            return profile;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static String getConfiguredUrl() {
        String value = System.getProperty(PROP_URL);
        if (value == null) {
            return null;
        }
        String trimmed = value.trim();
        return trimmed.isEmpty() ? null : trimmed;
    }

    private static UUID getConfiguredUuid() {
        String value = System.getProperty(PROP_UUID);
        if (value == null) {
            return null;
        }
        String trimmed = value.trim();
        if (trimmed.isEmpty()) {
            return null;
        }
        try {
            return UUID.fromString(trimmed);
        } catch (IllegalArgumentException ignored) {
            return null;
        }
    }

    private static String getConfiguredName() {
        String value = System.getProperty(PROP_NAME);
        return value == null ? "" : value.trim();
    }

    private static String getConfiguredModel() {
        String value = System.getProperty(PROP_MODEL);
        if (value != null && "slim".equalsIgnoreCase(value.trim())) {
            return "slim";
        }
        return "default";
    }

    private static boolean isTargetProfile(Object profile) {
        if (profile == null) {
            return false;
        }
        UUID configuredUuid = getConfiguredUuid();
        if (configuredUuid == null) {
            return false;
        }
        UUID profileId = getProfileId(profile);
        return configuredUuid.equals(profileId);
    }

    private static UUID getProfileId(Object profile) {
        Object result = invokeFirstZeroArg(profile, "getId", "id");
        return result instanceof UUID ? (UUID) result : null;
    }

    private static String getProfileName(Object profile) {
        Object result = invokeFirstZeroArg(profile, "getName", "name");
        return result instanceof String ? (String) result : null;
    }

    private static Object getProfileProperties(Object profile) {
        return invokeFirstZeroArg(profile, "getProperties", "properties");
    }

    private static String getPropertyName(Object property) {
        Object result = invokeFirstZeroArg(property, "getName", "name");
        return result instanceof String ? (String) result : null;
    }

    private static String getPropertyValue(Object property) {
        Object result = invokeFirstZeroArg(property, "getValue", "value");
        return result instanceof String ? (String) result : null;
    }

    private static Object invokeFirstZeroArg(Object target, String primary, String fallback) {
        if (target == null) {
            return null;
        }
        Class<?> cls = target.getClass();
        Method method = findZeroArgMethod(cls, primary);
        if (method == null) {
            method = findZeroArgMethod(cls, fallback);
        }
        if (method == null) {
            return null;
        }
        try {
            method.setAccessible(true);
            return method.invoke(target);
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static Method findZeroArgMethod(Class<?> cls, String name) {
        try {
            return cls.getMethod(name);
        } catch (NoSuchMethodException ignored) {
            return null;
        }
    }

    private static Collection<?> getTexturesProperties(Object profile) {
        Object properties = getProfileProperties(profile);
        if (properties == null) {
            return Collections.emptyList();
        }
        try {
            Method getMethod = properties.getClass().getMethod("get", Object.class);
            Object result = getMethod.invoke(properties, "textures");
            if (result instanceof Collection<?>) {
                return (Collection<?>) result;
            }
        } catch (Throwable ignored) {
            return Collections.emptyList();
        }
        return Collections.emptyList();
    }

    private static boolean hasTexturesProperty(Object profile) {
        Collection<?> textures = getTexturesProperties(profile);
        return textures != null && !textures.isEmpty();
    }

    private static boolean hasExternalTexturesProperty(Object profile, String configuredUrl) {
        Collection<?> textures = getTexturesProperties(profile);
        if (textures == null || textures.isEmpty()) {
            return false;
        }
        for (Object prop : textures) {
            String value = getPropertyValue(prop);
            if (value == null || value.isEmpty()) {
                continue;
            }
            String decoded = decodeBase64Utf8(value);
            if (decoded == null || !decoded.contains(configuredUrl)) {
                return true;
            }
        }
        return false;
    }

    private static String decodeBase64Utf8(String encoded) {
        try {
            byte[] decoded = Base64.getMimeDecoder().decode(encoded);
            return new String(decoded, StandardCharsets.UTF_8);
        } catch (IllegalArgumentException ignored) {
            return null;
        }
    }

    private static String buildEncodedTexturesPayload(UUID uuid, String name, String url, String model) {
        String simpleUuid = uuid.toString().replace("-", "");
        StringBuilder json = new StringBuilder(192);
        json.append("{\"timestamp\":");
        json.append(System.currentTimeMillis());
        json.append(",\"profileId\":\"");
        json.append(escapeJson(simpleUuid));
        json.append("\",\"profileName\":\"");
        json.append(escapeJson(name == null ? "" : name));
        json.append("\",\"textures\":{\"SKIN\":{\"url\":\"");
        json.append(escapeJson(url));
        json.append('"');
        if ("slim".equalsIgnoreCase(model)) {
            json.append(",\"metadata\":{\"model\":\"slim\"}");
        }
        json.append("}}}");
        return Base64.getEncoder().encodeToString(json.toString().getBytes(StandardCharsets.UTF_8));
    }

    private static String escapeJson(String input) {
        StringBuilder out = new StringBuilder(input.length());
        for (int i = 0; i < input.length(); i++) {
            char c = input.charAt(i);
            switch (c) {
                case '\\':
                    out.append("\\\\");
                    break;
                case '"':
                    out.append("\\\"");
                    break;
                case '\b':
                    out.append("\\b");
                    break;
                case '\f':
                    out.append("\\f");
                    break;
                case '\n':
                    out.append("\\n");
                    break;
                case '\r':
                    out.append("\\r");
                    break;
                case '\t':
                    out.append("\\t");
                    break;
                default:
                    if (c < 0x20) {
                        out.append(String.format("\\u%04x", (int) c));
                    } else {
                        out.append(c);
                    }
                    break;
            }
        }
        return out.toString();
    }

    private static ClassLoader resolveClassLoader(Object primary, ClassLoader fallback) {
        if (primary != null && primary.getClass().getClassLoader() != null) {
            return primary.getClass().getClassLoader();
        }
        if (fallback != null) {
            return fallback;
        }
        ClassLoader tccl = Thread.currentThread().getContextClassLoader();
        return tccl != null ? tccl : OfflineSkinHelper.class.getClassLoader();
    }

    private static Object createTexturesProperty(ClassLoader loader, String encodedPayload) throws Exception {
        Class<?> propertyClass = Class.forName("com.mojang.authlib.properties.Property", true, loader);
        try {
            Constructor<?> twoArg = propertyClass.getConstructor(String.class, String.class);
            return twoArg.newInstance("textures", encodedPayload);
        } catch (NoSuchMethodException ignored) {
            Constructor<?> threeArg = propertyClass.getConstructor(String.class, String.class, String.class);
            return threeArg.newInstance("textures", encodedPayload, null);
        }
    }

    private static Object createSkinTexture(ClassLoader loader, String url, String model) throws Exception {
        Class<?> textureClass = Class.forName("com.mojang.authlib.minecraft.MinecraftProfileTexture", true, loader);
        Map<String, String> metadata =
                "slim".equalsIgnoreCase(model) ? Collections.singletonMap("model", "slim") : Collections.emptyMap();
        Constructor<?> constructor = textureClass.getConstructor(String.class, Map.class);
        return constructor.newInstance(url, metadata);
    }

    private static Object createModernProfileTextures(ClassLoader loader, String url, String model) throws Exception {
        Class<?> texturesClass = Class.forName("com.mojang.authlib.minecraft.MinecraftProfileTextures", true, loader);
        Class<?> textureClass = Class.forName("com.mojang.authlib.minecraft.MinecraftProfileTexture", true, loader);
        Class<?> sigStateClass = Class.forName("com.mojang.authlib.SignatureState", true, loader);
        Object signedState = getEnumConstant(sigStateClass, "SIGNED");
        Object skinTexture = createSkinTexture(loader, url, model);
        Constructor<?> constructor =
                texturesClass.getConstructor(textureClass, textureClass, textureClass, sigStateClass);
        return constructor.newInstance(skinTexture, null, null, signedState);
    }

    private static Map<Object, Object> createLegacyTexturesMap(ClassLoader loader, String url, String model)
            throws Exception {
        Class<?> typeClass = Class.forName("com.mojang.authlib.minecraft.MinecraftProfileTexture$Type", true, loader);
        Object skinType = getEnumConstant(typeClass, "SKIN");
        Object skinTexture = createSkinTexture(loader, url, model);
        Map<Object, Object> map = new HashMap<Object, Object>();
        map.put(skinType, skinTexture);
        return map;
    }

    private static Object getEnumConstant(Class<?> enumClass, String name) {
        Object[] constants = enumClass.getEnumConstants();
        if (constants == null) {
            return null;
        }
        for (Object constant : constants) {
            if (constant instanceof Enum<?> && ((Enum<?>) constant).name().equals(name)) {
                return constant;
            }
        }
        return null;
    }

    private static Object createGameProfileWithProperty(ClassLoader loader, UUID uuid, String name, Object property)
            throws Exception {
        Class<?> gameProfileClass = Class.forName("com.mojang.authlib.GameProfile", true, loader);
        Class<?> propertyMapClass = Class.forName("com.mojang.authlib.properties.PropertyMap", true, loader);

        Constructor<?> threeArg = findConstructor(gameProfileClass, UUID.class, String.class, propertyMapClass);
        if (threeArg != null) {
            Object propertyMap = createPropertyMapWithProperty(loader, propertyMapClass, property);
            if (propertyMap != null) {
                return threeArg.newInstance(uuid, name, propertyMap);
            }
        }

        Constructor<?> twoArg = findConstructor(gameProfileClass, UUID.class, String.class);
        if (twoArg != null) {
            Object gameProfile = twoArg.newInstance(uuid, name);
            Object properties = getProfileProperties(gameProfile);
            if (properties != null) {
                Method putMethod = findPutMethod(properties.getClass());
                if (putMethod != null) {
                    putMethod.invoke(properties, "textures", property);
                }
            }
            return gameProfile;
        }

        return null;
    }

    private static Object createPropertyMapWithProperty(
            ClassLoader loader, Class<?> propertyMapClass, Object property) {
        try {
            Class<?> linkedMultimapClass = Class.forName("com.google.common.collect.LinkedHashMultimap", true, loader);
            Class<?> multimapClass = Class.forName("com.google.common.collect.Multimap", true, loader);
            Method createMethod = linkedMultimapClass.getMethod("create");
            Object multimap = createMethod.invoke(null);
            Method putMethod = findPutMethod(multimap.getClass());
            if (putMethod != null) {
                putMethod.invoke(multimap, "textures", property);
            }
            Constructor<?> mapFromMultimap = findConstructor(propertyMapClass, multimapClass);
            if (mapFromMultimap != null) {
                return mapFromMultimap.newInstance(multimap);
            }
        } catch (Throwable ignored) {
        }

        try {
            Constructor<?> noArg = propertyMapClass.getConstructor();
            Object propertyMap = noArg.newInstance();
            Method putMethod = findPutMethod(propertyMap.getClass());
            if (putMethod != null) {
                putMethod.invoke(propertyMap, "textures", property);
            }
            return propertyMap;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static Constructor<?> findConstructor(Class<?> cls, Class<?>... params) {
        try {
            return cls.getConstructor(params);
        } catch (NoSuchMethodException ignored) {
            return null;
        }
    }

    private static Method findPutMethod(Class<?> cls) {
        try {
            return cls.getMethod("put", Object.class, Object.class);
        } catch (NoSuchMethodException ignored) {
            return null;
        }
    }
}
