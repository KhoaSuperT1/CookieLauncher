package com.modrinth.theseus.agent;

import java.lang.ref.WeakReference;
import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Base64;
import java.util.Collection;
import java.util.Collections;
import java.util.HashMap;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import java.util.UUID;
import java.util.WeakHashMap;
import java.util.concurrent.ConcurrentHashMap;

public final class OfflineSkinHelper {
    public static final String PROP_UUID = "cookielauncher.offlineSkin.uuid";
    public static final String PROP_NAME = "cookielauncher.offlineSkin.name";
    public static final String PROP_URL = "cookielauncher.offlineSkin.url";
    public static final String PROP_MODEL = "cookielauncher.offlineSkin.model";

    private static final Map<String, String> SLIM_METADATA = Collections.singletonMap("model", "slim");

    private static volatile ConfigSnapshot cachedConfig;

    private static final ClassValue<ProfileAccessors> PROFILE_ACCESSORS = new ClassValue<ProfileAccessors>() {
        @Override
        protected ProfileAccessors computeValue(Class<?> cls) {
            Method getId = null;
            Method id = null;
            Method getName = null;
            Method name = null;
            Method getProperties = null;
            Method properties = null;
            for (Method method : cls.getMethods()) {
                if (method.getParameterCount() != 0) {
                    continue;
                }
                switch (method.getName()) {
                    case "getId":
                        getId = preferNonBridge(getId, method);
                        break;
                    case "id":
                        id = preferNonBridge(id, method);
                        break;
                    case "getName":
                        getName = preferNonBridge(getName, method);
                        break;
                    case "name":
                        name = preferNonBridge(name, method);
                        break;
                    case "getProperties":
                        getProperties = preferNonBridge(getProperties, method);
                        break;
                    case "properties":
                        properties = preferNonBridge(properties, method);
                        break;
                    default:
                        break;
                }
            }
            return new ProfileAccessors(
                    getId != null ? getId : id,
                    getName != null ? getName : name,
                    getProperties != null ? getProperties : properties);
        }
    };

    private static final ClassValue<PropertyAccessors> PROPERTY_ACCESSORS = new ClassValue<PropertyAccessors>() {
        @Override
        protected PropertyAccessors computeValue(Class<?> cls) {
            Method getName = null;
            Method name = null;
            Method getValue = null;
            Method value = null;
            for (Method method : cls.getMethods()) {
                if (method.getParameterCount() != 0) {
                    continue;
                }
                switch (method.getName()) {
                    case "getName":
                        getName = preferNonBridge(getName, method);
                        break;
                    case "name":
                        name = preferNonBridge(name, method);
                        break;
                    case "getValue":
                        getValue = preferNonBridge(getValue, method);
                        break;
                    case "value":
                        value = preferNonBridge(value, method);
                        break;
                    default:
                        break;
                }
            }
            return new PropertyAccessors(getName != null ? getName : name, getValue != null ? getValue : value);
        }
    };

    private static final ClassValue<MultimapAccessors> MULTIMAP_ACCESSORS = new ClassValue<MultimapAccessors>() {
        @Override
        protected MultimapAccessors computeValue(Class<?> cls) {
            Method get = null;
            Method put = null;
            for (Method method : cls.getMethods()) {
                String methodName = method.getName();
                int paramCount = method.getParameterCount();
                if (paramCount == 1 && "get".equals(methodName) && method.getParameterTypes()[0] == Object.class) {
                    get = preferNonBridge(get, method);
                } else if (paramCount == 2 && "put".equals(methodName)) {
                    Class<?>[] params = method.getParameterTypes();
                    if (params[0] == Object.class && params[1] == Object.class) {
                        put = preferNonBridge(put, method);
                    }
                }
            }
            return new MultimapAccessors(get, put);
        }
    };

    private static final ClassValue<LoaderCache> LOADER_CACHE_BY_CLASS = new ClassValue<LoaderCache>() {
        @Override
        protected LoaderCache computeValue(Class<?> type) {
            return new LoaderCache(type.getClassLoader());
        }
    };

    private static final Map<ClassLoader, WeakReference<LoaderCache>> LOADER_CACHES =
            Collections.synchronizedMap(new WeakHashMap<ClassLoader, WeakReference<LoaderCache>>());

    private OfflineSkinHelper() {}

    public static boolean isAllowedOfflineTextureUrl(String url) {
        String configuredUrl = getConfig().url;
        return configuredUrl != null && configuredUrl.equals(url);
    }

    public static Object getOfflinePackedTextures(Object profile) {
        try {
            ConfigSnapshot config = getConfig();
            if (config.url == null || !isTargetProfile(profile, config)) {
                return null;
            }
            if (hasTexturesProperty(profile)) {
                return null;
            }
            String name = getProfileName(profile);
            if (name == null || name.isEmpty()) {
                name = config.name;
            }
            String payload = buildEncodedTexturesPayload(config.uuid, name, config.url, config.model);
            return getLoaderCache(profile).createTexturesProperty(payload);
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static Object unpackOfflineTextures(Object property) {
        try {
            ConfigSnapshot config = getConfig();
            if (config.url == null || property == null) {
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
            if (decoded == null || !decoded.contains(config.url)) {
                return null;
            }
            String model = decoded.contains("\"model\":\"slim\"") ? "slim" : config.model;
            return getLoaderCache(property).getOrCreateModernProfileTextures(config.url, model);
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static Object getOfflineTexturesModern(Object profile) {
        try {
            ConfigSnapshot config = getConfig();
            if (config.url == null || !isTargetProfile(profile, config)) {
                return null;
            }
            if (hasExternalTexturesProperty(profile, config.url)) {
                return null;
            }
            return getLoaderCache(profile).getOrCreateModernProfileTextures(config.url, config.model);
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static Map<Object, Object> getOfflineTexturesLegacy(Object profile) {
        try {
            ConfigSnapshot config = getConfig();
            if (config.url == null || !isTargetProfile(profile, config)) {
                return null;
            }
            if (hasExternalTexturesProperty(profile, config.url)) {
                return null;
            }
            return getLoaderCache(profile).createLegacyTexturesMap(config.url, config.model);
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static Object fetchOfflineProfileModern(UUID profileId) {
        return fetchOfflineProfileModern(null, profileId);
    }

    public static Object fetchOfflineProfileModern(Object self, UUID profileId) {
        try {
            ConfigSnapshot config = getConfig();
            if (config.url == null || config.uuid == null || !config.uuid.equals(profileId)) {
                return null;
            }
            LoaderCache cache = getLoaderCache(self);
            String payload = buildEncodedTexturesPayload(config.uuid, config.name, config.url, config.model);
            Object property = cache.createTexturesProperty(payload);
            if (property == null) {
                return null;
            }
            Object gameProfile = cache.createGameProfileWithProperty(config.uuid, config.name, property);
            if (gameProfile == null) {
                return null;
            }
            return cache.createProfileResult(gameProfile);
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static Object fillOfflineProfileLegacy(Object profile) {
        try {
            ConfigSnapshot config = getConfig();
            if (config.url == null || !isTargetProfile(profile, config)) {
                return null;
            }
            if (hasTexturesProperty(profile)) {
                return null;
            }
            String name = getProfileName(profile);
            if (name == null || name.isEmpty()) {
                name = config.name;
            }
            String payload = buildEncodedTexturesPayload(config.uuid, name, config.url, config.model);
            Object property = getLoaderCache(profile).createTexturesProperty(payload);
            if (property == null) {
                return null;
            }
            Object properties = getProfileProperties(profile);
            if (properties == null) {
                return null;
            }
            Method putMethod = MULTIMAP_ACCESSORS.get(properties.getClass()).put;
            if (putMethod == null) {
                return null;
            }
            putMethod.invoke(properties, "textures", property);
            return profile;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static ConfigSnapshot getConfig() {
        String rawUuid = System.getProperty(PROP_UUID);
        String rawName = System.getProperty(PROP_NAME);
        String rawUrl = System.getProperty(PROP_URL);
        String rawModel = System.getProperty(PROP_MODEL);
        ConfigSnapshot snapshot = cachedConfig;
        if (snapshot != null && snapshot.matches(rawUuid, rawName, rawUrl, rawModel)) {
            return snapshot;
        }
        snapshot = new ConfigSnapshot(rawUuid, rawName, rawUrl, rawModel);
        cachedConfig = snapshot;
        return snapshot;
    }

    private static String parseUrl(String value) {
        if (value == null) {
            return null;
        }
        String trimmed = value.trim();
        return trimmed.isEmpty() ? null : trimmed;
    }

    private static UUID parseUuid(String value) {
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

    private static String normalizeModel(String model) {
        return model != null && "slim".equalsIgnoreCase(model.trim()) ? "slim" : "default";
    }

    private static boolean isTargetProfile(Object profile, ConfigSnapshot config) {
        if (profile == null || config.uuid == null) {
            return false;
        }
        return config.uuid.equals(getProfileId(profile));
    }

    private static UUID getProfileId(Object profile) {
        if (profile == null) {
            return null;
        }
        Object result = invokeZeroArg(PROFILE_ACCESSORS.get(profile.getClass()).id, profile);
        return result instanceof UUID ? (UUID) result : null;
    }

    private static String getProfileName(Object profile) {
        if (profile == null) {
            return null;
        }
        Object result = invokeZeroArg(PROFILE_ACCESSORS.get(profile.getClass()).name, profile);
        return result instanceof String ? (String) result : null;
    }

    private static Object getProfileProperties(Object profile) {
        if (profile == null) {
            return null;
        }
        return invokeZeroArg(PROFILE_ACCESSORS.get(profile.getClass()).properties, profile);
    }

    private static String getPropertyName(Object property) {
        if (property == null) {
            return null;
        }
        Object result = invokeZeroArg(PROPERTY_ACCESSORS.get(property.getClass()).name, property);
        return result instanceof String ? (String) result : null;
    }

    private static String getPropertyValue(Object property) {
        if (property == null) {
            return null;
        }
        Object result = invokeZeroArg(PROPERTY_ACCESSORS.get(property.getClass()).value, property);
        return result instanceof String ? (String) result : null;
    }

    private static Object invokeZeroArg(Method method, Object target) {
        if (method == null || target == null) {
            return null;
        }
        try {
            return method.invoke(target);
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static Method preferNonBridge(Method current, Method candidate) {
        if (current == null || (current.isBridge() && !candidate.isBridge())) {
            return candidate;
        }
        return current;
    }

    private static Method makeAccessible(Method method) {
        if (method == null) {
            return null;
        }
        try {
            method.setAccessible(true);
        } catch (RuntimeException ignored) {
        }
        return method;
    }

    private static Collection<?> getTexturesProperties(Object profile) {
        Object properties = getProfileProperties(profile);
        if (properties == null) {
            return Collections.emptyList();
        }
        Method getMethod = MULTIMAP_ACCESSORS.get(properties.getClass()).get;
        if (getMethod == null) {
            return Collections.emptyList();
        }
        try {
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

    private static LoaderCache getLoaderCache(Object anchor) {
        if (anchor != null && anchor.getClass().getClassLoader() != null) {
            return LOADER_CACHE_BY_CLASS.get(anchor.getClass());
        }
        return getLoaderCacheByLoader(resolveClassLoader(null, null));
    }

    private static LoaderCache getLoaderCacheByLoader(ClassLoader loader) {
        synchronized (LOADER_CACHES) {
            WeakReference<LoaderCache> ref = LOADER_CACHES.get(loader);
            LoaderCache cache = ref != null ? ref.get() : null;
            if (cache == null) {
                cache = new LoaderCache(loader);
                LOADER_CACHES.put(loader, new WeakReference<LoaderCache>(cache));
            }
            return cache;
        }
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

    private static Class<?> loadClassOrNull(ClassLoader loader, String className) {
        if (loader == null) {
            return null;
        }
        try {
            return Class.forName(className, true, loader);
        } catch (ClassNotFoundException ignored) {
            return null;
        }
    }

    private static Constructor<?> findPublicConstructor(Class<?> cls, Class<?>... params) {
        if (cls == null) {
            return null;
        }
        for (Constructor<?> ctor : cls.getConstructors()) {
            if (Arrays.equals(ctor.getParameterTypes(), params)) {
                return ctor;
            }
        }
        return null;
    }

    private static final class ConfigSnapshot {
        final String rawUuid;
        final String rawName;
        final String rawUrl;
        final String rawModel;
        final UUID uuid;
        final String name;
        final String url;
        final String model;

        ConfigSnapshot(String rawUuid, String rawName, String rawUrl, String rawModel) {
            this.rawUuid = rawUuid;
            this.rawName = rawName;
            this.rawUrl = rawUrl;
            this.rawModel = rawModel;
            this.uuid = parseUuid(rawUuid);
            this.name = rawName == null ? "" : rawName.trim();
            this.url = parseUrl(rawUrl);
            this.model = normalizeModel(rawModel);
        }

        boolean matches(String rawUuid, String rawName, String rawUrl, String rawModel) {
            return Objects.equals(this.rawUuid, rawUuid)
                    && Objects.equals(this.rawName, rawName)
                    && Objects.equals(this.rawUrl, rawUrl)
                    && Objects.equals(this.rawModel, rawModel);
        }
    }

    private static final class ProfileAccessors {
        final Method id;
        final Method name;
        final Method properties;

        ProfileAccessors(Method id, Method name, Method properties) {
            this.id = makeAccessible(id);
            this.name = makeAccessible(name);
            this.properties = makeAccessible(properties);
        }
    }

    private static final class PropertyAccessors {
        final Method name;
        final Method value;

        PropertyAccessors(Method name, Method value) {
            this.name = makeAccessible(name);
            this.value = makeAccessible(value);
        }
    }

    private static final class MultimapAccessors {
        final Method get;
        final Method put;

        MultimapAccessors(Method get, Method put) {
            this.get = makeAccessible(get);
            this.put = makeAccessible(put);
        }
    }

    private static final class LoaderCache {
        private final WeakReference<ClassLoader> loaderRef;
        private final Object initLock = new Object();
        private final ConcurrentHashMap<String, Object> skinTextureCache = new ConcurrentHashMap<String, Object>();
        private final ConcurrentHashMap<String, Object> modernTexturesCache = new ConcurrentHashMap<String, Object>();

        private volatile boolean propertyInitDone;
        private Constructor<?> propertyTwoArgCtor;
        private Constructor<?> propertyThreeArgCtor;

        private volatile boolean textureInitDone;
        private Class<?> textureClass;
        private Constructor<?> textureCtor;

        private volatile boolean skinTypeInitDone;
        private Object skinType;

        private volatile boolean modernTexturesInitDone;
        private Constructor<?> modernTexturesCtor;
        private Object signedState;

        private volatile boolean propertyMapInitDone;
        private Class<?> propertyMapClass;
        private Constructor<?> propertyMapNoArgCtor;
        private Constructor<?> propertyMapFromMultimapCtor;
        private Method linkedMultimapCreate;

        private volatile boolean gameProfileInitDone;
        private Class<?> gameProfileClass;
        private Constructor<?> gameProfileTwoArgCtor;
        private Constructor<?> gameProfileThreeArgCtor;

        private volatile boolean profileResultInitDone;
        private Constructor<?> profileResultCtor;

        LoaderCache(ClassLoader loader) {
            this.loaderRef = new WeakReference<ClassLoader>(loader);
        }

        Object createTexturesProperty(String encodedPayload) throws Exception {
            ensurePropertyInit();
            if (propertyTwoArgCtor != null) {
                return propertyTwoArgCtor.newInstance("textures", encodedPayload);
            }
            if (propertyThreeArgCtor != null) {
                return propertyThreeArgCtor.newInstance("textures", encodedPayload, null);
            }
            return null;
        }

        Object getOrCreateModernProfileTextures(String url, String model) throws Exception {
            String normalizedModel = normalizeModel(model);
            String key = url + "|" + normalizedModel;
            Object cached = modernTexturesCache.get(key);
            if (cached != null) {
                return cached;
            }
            ensureModernTexturesInit();
            if (modernTexturesCtor == null || signedState == null) {
                return null;
            }
            Object skinTexture = getOrCreateSkinTexture(url, normalizedModel);
            if (skinTexture == null) {
                return null;
            }
            Object created = modernTexturesCtor.newInstance(skinTexture, null, null, signedState);
            Object existing = modernTexturesCache.putIfAbsent(key, created);
            return existing != null ? existing : created;
        }

        Map<Object, Object> createLegacyTexturesMap(String url, String model) throws Exception {
            Object type = getSkinType();
            Object skinTexture = getOrCreateSkinTexture(url, model);
            if (type == null || skinTexture == null) {
                return null;
            }
            Map<Object, Object> map = new HashMap<Object, Object>();
            map.put(type, skinTexture);
            return map;
        }

        Object createGameProfileWithProperty(UUID uuid, String name, Object property) throws Exception {
            ensureGameProfileInit();
            if (gameProfileThreeArgCtor != null) {
                Object propertyMap = createPropertyMapWithProperty(property);
                if (propertyMap != null) {
                    return gameProfileThreeArgCtor.newInstance(uuid, name, propertyMap);
                }
            }
            if (gameProfileTwoArgCtor != null) {
                Object gameProfile = gameProfileTwoArgCtor.newInstance(uuid, name);
                Object properties = getProfileProperties(gameProfile);
                if (properties != null) {
                    Method putMethod = MULTIMAP_ACCESSORS.get(properties.getClass()).put;
                    if (putMethod != null) {
                        putMethod.invoke(properties, "textures", property);
                    }
                }
                return gameProfile;
            }
            return null;
        }

        Object createProfileResult(Object gameProfile) throws Exception {
            ensureProfileResultInit();
            if (profileResultCtor == null) {
                return null;
            }
            return profileResultCtor.newInstance(gameProfile, Collections.emptySet());
        }

        private Object getOrCreateSkinTexture(String url, String model) throws Exception {
            String normalizedModel = normalizeModel(model);
            String key = url + "|" + normalizedModel;
            Object cached = skinTextureCache.get(key);
            if (cached != null) {
                return cached;
            }
            ensureTextureInit();
            if (textureCtor == null) {
                return null;
            }
            Map<String, String> metadata =
                    "slim".equals(normalizedModel) ? SLIM_METADATA : Collections.<String, String>emptyMap();
            Object created = textureCtor.newInstance(url, metadata);
            Object existing = skinTextureCache.putIfAbsent(key, created);
            return existing != null ? existing : created;
        }

        private Object createPropertyMapWithProperty(Object property) {
            ensurePropertyMapInit();
            if (linkedMultimapCreate != null && propertyMapFromMultimapCtor != null) {
                try {
                    Object multimap = linkedMultimapCreate.invoke(null);
                    if (multimap != null) {
                        Method putMethod = MULTIMAP_ACCESSORS.get(multimap.getClass()).put;
                        if (putMethod != null) {
                            putMethod.invoke(multimap, "textures", property);
                        }
                        return propertyMapFromMultimapCtor.newInstance(multimap);
                    }
                } catch (Throwable ignored) {
                }
            }
            if (propertyMapNoArgCtor != null) {
                try {
                    Object propertyMap = propertyMapNoArgCtor.newInstance();
                    Method putMethod = MULTIMAP_ACCESSORS.get(propertyMap.getClass()).put;
                    if (putMethod != null) {
                        putMethod.invoke(propertyMap, "textures", property);
                    }
                    return propertyMap;
                } catch (Throwable ignored) {
                    return null;
                }
            }
            return null;
        }

        private Object getSkinType() {
            if (!skinTypeInitDone) {
                synchronized (initLock) {
                    if (!skinTypeInitDone) {
                        Class<?> typeClass = loadClassOrNull(
                                loaderRef.get(), "com.mojang.authlib.minecraft.MinecraftProfileTexture$Type");
                        if (typeClass != null) {
                            skinType = getEnumConstant(typeClass, "SKIN");
                        }
                        skinTypeInitDone = true;
                    }
                }
            }
            return skinType;
        }

        private void ensurePropertyInit() {
            if (propertyInitDone) {
                return;
            }
            synchronized (initLock) {
                if (propertyInitDone) {
                    return;
                }
                Class<?> propertyClass = loadClassOrNull(loaderRef.get(), "com.mojang.authlib.properties.Property");
                propertyTwoArgCtor = findPublicConstructor(propertyClass, String.class, String.class);
                propertyThreeArgCtor = findPublicConstructor(propertyClass, String.class, String.class, String.class);
                propertyInitDone = true;
            }
        }

        private void ensureTextureInit() {
            if (textureInitDone) {
                return;
            }
            synchronized (initLock) {
                ensureTextureInitLocked();
            }
        }

        private void ensureTextureInitLocked() {
            if (textureInitDone) {
                return;
            }
            textureClass = loadClassOrNull(loaderRef.get(), "com.mojang.authlib.minecraft.MinecraftProfileTexture");
            textureCtor = findPublicConstructor(textureClass, String.class, Map.class);
            textureInitDone = true;
        }

        private void ensureModernTexturesInit() {
            if (modernTexturesInitDone) {
                return;
            }
            synchronized (initLock) {
                if (modernTexturesInitDone) {
                    return;
                }
                Class<?> texturesClass =
                        loadClassOrNull(loaderRef.get(), "com.mojang.authlib.minecraft.MinecraftProfileTextures");
                ensureTextureInitLocked();
                Class<?> sigStateClass = loadClassOrNull(loaderRef.get(), "com.mojang.authlib.SignatureState");
                if (texturesClass != null && textureClass != null && sigStateClass != null) {
                    signedState = getEnumConstant(sigStateClass, "SIGNED");
                    modernTexturesCtor = findPublicConstructor(
                            texturesClass, textureClass, textureClass, textureClass, sigStateClass);
                }
                modernTexturesInitDone = true;
            }
        }

        private void ensurePropertyMapInit() {
            if (propertyMapInitDone) {
                return;
            }
            synchronized (initLock) {
                ensurePropertyMapInitLocked();
            }
        }

        private void ensurePropertyMapInitLocked() {
            if (propertyMapInitDone) {
                return;
            }
            propertyMapClass = loadClassOrNull(loaderRef.get(), "com.mojang.authlib.properties.PropertyMap");
            if (propertyMapClass != null) {
                propertyMapNoArgCtor = findPublicConstructor(propertyMapClass);
                Class<?> linkedMultimapClass =
                        loadClassOrNull(loaderRef.get(), "com.google.common.collect.LinkedHashMultimap");
                Class<?> multimapClass = loadClassOrNull(loaderRef.get(), "com.google.common.collect.Multimap");
                if (linkedMultimapClass != null && multimapClass != null) {
                    for (Method method : linkedMultimapClass.getMethods()) {
                        if (Modifier.isStatic(method.getModifiers())
                                && method.getParameterCount() == 0
                                && "create".equals(method.getName())) {
                            linkedMultimapCreate = makeAccessible(preferNonBridge(linkedMultimapCreate, method));
                        }
                    }
                    propertyMapFromMultimapCtor = findPublicConstructor(propertyMapClass, multimapClass);
                }
            }
            propertyMapInitDone = true;
        }

        private void ensureGameProfileInit() {
            if (gameProfileInitDone) {
                return;
            }
            synchronized (initLock) {
                ensureGameProfileInitLocked();
            }
        }

        private void ensureGameProfileInitLocked() {
            if (gameProfileInitDone) {
                return;
            }
            gameProfileClass = loadClassOrNull(loaderRef.get(), "com.mojang.authlib.GameProfile");
            ensurePropertyMapInitLocked();
            if (gameProfileClass != null) {
                if (propertyMapClass != null) {
                    gameProfileThreeArgCtor =
                            findPublicConstructor(gameProfileClass, UUID.class, String.class, propertyMapClass);
                }
                gameProfileTwoArgCtor = findPublicConstructor(gameProfileClass, UUID.class, String.class);
            }
            gameProfileInitDone = true;
        }

        private void ensureProfileResultInit() {
            if (profileResultInitDone) {
                return;
            }
            synchronized (initLock) {
                if (profileResultInitDone) {
                    return;
                }
                ensureGameProfileInitLocked();
                Class<?> profileResultClass =
                        loadClassOrNull(loaderRef.get(), "com.mojang.authlib.yggdrasil.ProfileResult");
                if (profileResultClass != null && gameProfileClass != null) {
                    profileResultCtor = findPublicConstructor(profileResultClass, gameProfileClass, Set.class);
                }
                profileResultInitDone = true;
            }
        }
    }
}
