const { contextBridge, ipcRenderer } = require('electron');

contextBridge.exposeInMainWorld('phang', {
  pickVideos: () => ipcRenderer.invoke('phang:pickVideos'),
  loginTikTok: (accountId) => ipcRenderer.invoke('phang:loginTikTok', accountId),
  logoutTikTok: (accountId) => ipcRenderer.invoke('phang:logoutTikTok', accountId),
  fetchStreamKey: (accountId) => ipcRenderer.invoke('phang:fetchStreamKey', accountId),
  importProducts: (accountId) => ipcRenderer.invoke('phang:importProducts', accountId),
  pickImage: () => ipcRenderer.invoke('phang:pickImage'),
  showReplyHub: (sessionId) => ipcRenderer.invoke('phang:showReplyHub', sessionId),
  monitorLive: (handle) => ipcRenderer.invoke('phang:monitorLive', handle),
  monitorWall: () => ipcRenderer.invoke('phang:monitorWall'),
  openDataFolder: () => ipcRenderer.invoke('phang:openDataFolder'),
  openExternal: (url) => ipcRenderer.invoke('phang:openExternal', url),
});
