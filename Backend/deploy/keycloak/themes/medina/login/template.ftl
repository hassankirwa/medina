<#-- Medina frame for every Keycloak login page: wave background, centred card, logo. -->
<#import "footer.ftl" as loginFooter>
<#macro registrationLayout bodyClass="" displayInfo=false displayMessage=true displayRequiredFields=false>
<!DOCTYPE html>
<html class="${properties.kcHtmlClass!}" lang="${lang}"<#if realm.internationalizationEnabled> dir="${(locale.rtl)?then('rtl','ltr')}"</#if>>
<head>
    <meta charset="utf-8">
    <meta name="robots" content="noindex, nofollow">
    <#if properties.meta?has_content>
        <#list properties.meta?split(' ') as meta>
            <meta name="${meta?split('==')[0]}" content="${meta?split('==')[1]}"/>
        </#list>
    </#if>
    <meta name="theme-color" content="#0b4fd1">
    <title>${msg("loginTitle")}</title>
    <link rel="icon" type="image/png" href="${url.resourcesPath}/img/logo.png" />
    <#if properties.styles?has_content>
        <#list properties.styles?split(' ') as style>
            <link href="${url.resourcesPath}/${style}" rel="stylesheet" />
        </#list>
    </#if>
    <script type="importmap">
        { "imports": { "rfc4648": "${url.resourcesCommonPath}/vendor/rfc4648/rfc4648.js" } }
    </script>
    <#if scripts??>
        <#list scripts as script>
            <script src="${script}" type="text/javascript"></script>
        </#list>
    </#if>
    <script type="module">
        <#outputformat "JavaScript">
        import { startSessionPolling } from ${(url.resourcesPath + "/js/authChecker.js")?c};
        startSessionPolling(${url.ssoLoginInOtherTabsUrl?c});
        </#outputformat>
    </script>
    <#if authenticationSession??>
        <script type="module">
            <#outputformat "JavaScript">
            import { checkAuthSession } from ${(url.resourcesPath + "/js/authChecker.js")?c};
            checkAuthSession(${authenticationSession.authSessionIdHash?c});
            </#outputformat>
        </script>
    </#if>
</head>
<body class="${properties.kcBodyClass!} ${bodyClass}" data-page-id="login-${pageId}">
<svg class="mr-waves" aria-hidden="true" viewBox="0 0 1600 1000" preserveAspectRatio="none">
    <defs>
        <linearGradient id="bl" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#9cc0f7" stop-opacity=".55"/><stop offset="1" stop-color="#1d5ee6" stop-opacity=".85"/></linearGradient>
        <linearGradient id="tr" x1="1" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#1d5ee6" stop-opacity=".75"/><stop offset="1" stop-color="#bcd3fb" stop-opacity=".15"/></linearGradient>
    </defs>
    <path d="M0 640 C 240 680 420 800 560 1000 L 0 1000 Z" fill="url(#bl)"/>
    <path d="M0 720 C 200 760 360 860 450 1000 L 0 1000 Z" fill="#1d5ee6" opacity=".35"/>
    <path d="M0 770 C 220 800 400 900 500 1000" fill="none" stroke="#e53935" stroke-width="3"/>
    <path d="M1600 60 C 1460 250 1330 420 1120 560 C 1350 500 1500 420 1600 360 Z" fill="url(#tr)"/>
    <path d="M1600 90 C 1490 270 1400 380 1260 480" fill="none" stroke="#e53935" stroke-width="3"/>
</svg>
<div class="${properties.kcLoginClass!}">
    <main class="${properties.kcFormCardClass!}">
        <img class="mr-logo" src="${url.resourcesPath}/img/logo.png" alt="Medina Remedies Limited"/>
        <header class="${properties.kcFormHeaderClass!}">
            <#if realm.internationalizationEnabled && locale.supported?size gt 1>
                <nav class="mr-locale" aria-label="${msg("languages")}">
                    <#list locale.supported as l>
                        <a href="${l.url}"<#if l.label == locale.current> aria-current="true"</#if>>${l.label}</a>
                    </#list>
                </nav>
            </#if>
            <#if !(auth?has_content && auth.showUsername() && !auth.showResetCredentials())>
                <h1 id="kc-page-title"><#nested "header"></h1>
                <#if displayRequiredFields>
                    <p class="mr-subtitle"><span class="mr-required">*</span> ${msg("requiredFields")}</p>
                </#if>
            <#else>
                <#nested "show-username">
                <div id="kc-username" class="mr-attempted">
                    <span id="kc-attempted-username">${auth.attemptedUsername}</span>
                    <a id="reset-login" href="${url.loginRestartFlowUrl}">${msg("restartLoginTooltip")}</a>
                </div>
            </#if>
        </header>

        <div id="kc-content">
            <#if displayMessage && message?has_content && (message.type != 'warning' || !isAppInitiatedAction??)>
                <div class="${properties.kcAlertClass!} mr-alert-${message.type}" role="alert">
                    <span class="${properties.kcAlertTitleClass!}">${kcSanitize(message.summary)?no_esc}</span>
                </div>
            </#if>

            <#nested "form">

            <#if auth?has_content && auth.showTryAnotherWayLink()>
                <form id="kc-select-try-another-way-form" action="${url.loginAction}" method="post">
                    <input type="hidden" name="tryAnotherWay" value="on"/>
                    <button type="submit" class="mr-link-button">${msg("doTryAnotherWay")}</button>
                </form>
            </#if>

            <#nested "socialProviders">

            <#if displayInfo>
                <div id="kc-info" class="${properties.kcSignUpClass!}"><#nested "info"></div>
            </#if>
        </div>
        <@loginFooter.content/>
    </main>
    <p class="mr-secure"><span class="mr-icon mr-icon-lock" aria-hidden="true"></span>${msg("secureAccess")}</p>
</div>
</body>
</html>
</#macro>
